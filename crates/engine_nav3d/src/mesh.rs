//! 다층 높이 격자: 칸마다 위에서 아래로 광선을 쏴 바닥(스팬)을 모으고, 경사·머리 위 공간·반지름으로 거른 뒤 A*로 찾는다.
#![expect(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    clippy::many_single_char_names,
    reason = "격자 번호 ↔ 좌표 변환 (칸 수는 수백만 아래), 광선·A* 공식 (a, b, g, h, n)"
)]

use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::BinaryHeap;

use glam::{DVec3, Vec3};

use crate::NavMesh3d;

/// 바닥 하나 (한 칸 기둥 안의 걸을 수 있는 면).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Span3d {
    /// 칸 x
    pub x: u32,
    /// 칸 z
    pub z: u32,
    /// 바닥 높이 (월드 y)
    pub y: f32,
    /// 반지름만큼 둘레가 이어져 서 있을 수 있는지
    pub walkable: bool,
}

/// 구운 내비메시.
#[derive(Debug, Clone, Default)]
pub struct NavData3d {
    /// x 칸 수
    pub nx: usize,
    /// z 칸 수
    pub nz: usize,
    /// 칸마다 스팬 번호 (z 줄마다 x 순서)
    pub columns: Vec<Vec<u32>>,
    /// 스팬
    pub spans: Vec<Span3d>,
    /// 구웠는지
    pub baked: bool,
    /// 구울 때마다 오른다 (에이전트가 길을 다시 찾음)
    pub revision: u32,
    /// 굽는 데 걸린 시간 (ms)
    pub bake_ms: f64,
    /// 구울 때의 고정 콜라이더 지문 (바뀌면 다시 굽는다)
    pub source: u64,
}

impl PartialEq for NavData3d {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// 찾은 길.
#[derive(Debug, Clone, PartialEq)]
pub struct NavPath3d {
    /// 꺾이는 점 (출발 → 목표, 바닥 높이)
    pub points: Vec<DVec3>,
    /// 길이 (m)
    pub length: f64,
    /// 열어 본 스팬 수
    pub visited: usize,
}

/// 광선 질의: (출발점, 위로?, 최대 거리) → (거리, 법선).
pub type Probe<'a> = dyn Fn(DVec3, bool, f32) -> Option<(f32, Vec3)> + 'a;

/// 영역을 굽는다.
pub fn bake(settings: &NavMesh3d, min: DVec3, probe: &Probe<'_>) -> NavData3d {
    let cell = f64::from(settings.cell.max(0.05));
    let nx = ((f64::from(settings.size.x) / cell).ceil() as usize).clamp(1, 4096);
    let nz = ((f64::from(settings.size.z) / cell).ceil() as usize).clamp(1, 4096);
    let top = min.y + f64::from(settings.size.y);
    let cos_slope = settings.max_slope.to_radians().cos();
    let mut data = NavData3d {
        nx,
        nz,
        columns: vec![Vec::new(); nx * nz],
        baked: true,
        ..NavData3d::default()
    };
    for z in 0..nz {
        for x in 0..nx {
            let cx = min.x + (x as f64 + 0.5) * cell;
            let cz = min.z + (z as f64 + 0.5) * cell;
            let mut y = top;
            for _ in 0..16 {
                let Some((d, normal)) = probe(DVec3::new(cx, y, cz), false, (y - min.y) as f32)
                else {
                    break;
                };
                let hit = y - f64::from(d);
                if normal.y >= cos_slope
                    && probe(DVec3::new(cx, hit + 0.05, cz), true, settings.agent_height).is_none()
                {
                    let id = data.spans.len() as u32;
                    data.spans.push(Span3d {
                        x: x as u32,
                        z: z as u32,
                        y: hit as f32,
                        walkable: false,
                    });
                    data.columns[z * nx + x].push(id);
                }
                y = hit - 0.02;
                if y <= min.y {
                    break;
                }
            }
        }
    }
    erode(&mut data, settings);
    data
}

/// 반지름 안 모든 칸에 높이가 이어지는 바닥이 있어야 서 있을 수 있다.
fn erode(data: &mut NavData3d, settings: &NavMesh3d) {
    let r = (settings.agent_radius / settings.cell.max(0.05)).ceil() as i64;
    let climb = settings.max_climb;
    let walkable: Vec<bool> = data
        .spans
        .iter()
        .map(|s| {
            for dz in -r..=r {
                for dx in -r..=r {
                    if dx * dx + dz * dz > r * r {
                        continue;
                    }
                    let Some(col) = data.column(i64::from(s.x) + dx, i64::from(s.z) + dz) else {
                        return false;
                    };
                    if !col
                        .iter()
                        .any(|&o| (data.spans[o as usize].y - s.y).abs() <= climb)
                    {
                        return false;
                    }
                }
            }
            true
        })
        .collect();
    for (span, w) in data.spans.iter_mut().zip(walkable) {
        span.walkable = w;
    }
}

#[derive(PartialEq)]
struct Open {
    f: f64,
    h: f64,
    order: u32,
    span: u32,
}

impl Eq for Open {}

impl Ord for Open {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .f
            .total_cmp(&self.f)
            .then_with(|| other.h.total_cmp(&self.h))
            .then_with(|| other.order.cmp(&self.order))
    }
}

impl PartialOrd for Open {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

struct Scratch {
    cost: Vec<f64>,
    from: Vec<u32>,
    stamp: Vec<u32>,
    generation: u32,
    heap: BinaryHeap<Open>,
    around: Vec<u32>,
}

thread_local! {
    static SCRATCH: RefCell<Scratch> = const {
        RefCell::new(Scratch {
            cost: Vec::new(),
            from: Vec::new(),
            stamp: Vec::new(),
            generation: 0,
            heap: BinaryHeap::new(),
            around: Vec::new(),
        })
    };
}

impl NavData3d {
    /// 칸 (x, z)의 스팬 번호들 (밖이면 `None`).
    #[must_use]
    pub fn column(&self, x: i64, z: i64) -> Option<&[u32]> {
        if x < 0 || z < 0 || x >= self.nx as i64 || z >= self.nz as i64 {
            return None;
        }
        Some(&self.columns[z as usize * self.nx + x as usize])
    }

    /// 걸을 수 있는 스팬 수.
    #[must_use]
    pub fn walkable(&self) -> usize {
        self.spans.iter().filter(|s| s.walkable).count()
    }

    fn center(nav: &NavMesh3d, min: DVec3, s: &Span3d) -> DVec3 {
        let cell = f64::from(nav.cell.max(0.05));
        DVec3::new(
            min.x + (f64::from(s.x) + 0.5) * cell,
            f64::from(s.y),
            min.z + (f64::from(s.z) + 0.5) * cell,
        )
    }

    /// 칸 (x, z)에서 높이 `y`와 `climb` 안으로 이어지는 걸을 수 있는 스팬.
    fn step(&self, x: i64, z: i64, y: f32, climb: f32) -> Option<u32> {
        self.column(x, z)?
            .iter()
            .copied()
            .filter(|&o| {
                self.spans[o as usize].walkable && (self.spans[o as usize].y - y).abs() <= climb
            })
            .min_by(|&a, &b| {
                (self.spans[a as usize].y - y)
                    .abs()
                    .total_cmp(&(self.spans[b as usize].y - y).abs())
            })
    }

    /// 월드 점에 가장 가까운 걸을 수 있는 스팬 (4칸 안에서, 높이 차 2 m 안).
    #[must_use]
    pub fn locate(&self, nav: &NavMesh3d, min: DVec3, p: DVec3) -> Option<u32> {
        let cell = f64::from(nav.cell.max(0.05));
        let cx = ((p.x - min.x) / cell).floor() as i64;
        let cz = ((p.z - min.z) / cell).floor() as i64;
        let mut best: Option<(f64, u32)> = None;
        for ring in 0..=4i64 {
            for dz in -ring..=ring {
                for dx in -ring..=ring {
                    if dx.abs().max(dz.abs()) != ring {
                        continue;
                    }
                    let Some(col) = self.column(cx + dx, cz + dz) else {
                        continue;
                    };
                    for &id in col {
                        let s = &self.spans[id as usize];
                        let dy = f64::from(s.y) - p.y;
                        if !s.walkable || !(-2.0..=0.6).contains(&dy) {
                            continue;
                        }
                        let d = (Self::center(nav, min, s) - p).length();
                        if best.is_none_or(|(bd, _)| d < bd) {
                            best = Some((d, id));
                        }
                    }
                }
            }
            if best.is_some() {
                break;
            }
        }
        best.map(|(_, id)| id)
    }

    /// 이웃 스팬 (8방향, 모서리를 가로지르지 않음).
    fn neighbors(&self, id: u32, climb: f32, out: &mut Vec<u32>) {
        out.clear();
        let s = self.spans[id as usize];
        let (x, z) = (i64::from(s.x), i64::from(s.z));
        for (dx, dz) in [
            (1, 0),
            (-1, 0),
            (0, 1),
            (0, -1),
            (1, 1),
            (1, -1),
            (-1, 1),
            (-1, -1),
        ] {
            let Some(n) = self.step(x + dx, z + dz, s.y, climb) else {
                continue;
            };
            if dx != 0
                && dz != 0
                && (self.step(x + dx, z, s.y, climb).is_none()
                    || self.step(x, z + dz, s.y, climb).is_none())
            {
                continue;
            }
            out.push(n);
        }
    }

    /// 두 점 사이를 바닥이 끊기지 않고 걸어갈 수 있는지 (반 칸 간격 표본).
    fn line_of_sight(&self, nav: &NavMesh3d, min: DVec3, a: DVec3, b: DVec3) -> bool {
        let cell = f64::from(nav.cell.max(0.05));
        let flat = DVec3::new(b.x - a.x, 0.0, b.z - a.z);
        let steps = (flat.length() / (cell * 0.5)).ceil().max(1.0) as usize;
        let mut y = a.y as f32;
        for i in 0..=steps {
            let p = a + flat * (i as f64 / steps as f64);
            let x = ((p.x - min.x) / cell).floor() as i64;
            let z = ((p.z - min.z) / cell).floor() as i64;
            let Some(id) = self.step(x, z, y, nav.max_climb) else {
                return false;
            };
            y = self.spans[id as usize].y;
        }
        (f64::from(y) - b.y).abs() <= f64::from(nav.max_climb)
    }

    /// 두 월드 점 사이 길 (A* 다음 시야 다듬기).
    #[must_use]
    pub fn find_path(
        &self,
        nav: &NavMesh3d,
        min: DVec3,
        from: DVec3,
        to: DVec3,
    ) -> Option<NavPath3d> {
        let start = self.locate(nav, min, from)?;
        let goal = self.locate(nav, min, to)?;
        let (cells, visited) = self.astar(nav, min, start, goal)?;
        let mut raw: Vec<DVec3> = cells
            .iter()
            .map(|&id| Self::center(nav, min, &self.spans[id as usize]))
            .collect();
        let start_y = f64::from(self.spans[start as usize].y);
        let goal_y = f64::from(self.spans[goal as usize].y);
        raw[0] = DVec3::new(from.x, start_y, from.z);
        let last = raw.len() - 1;
        raw[last] = DVec3::new(to.x, goal_y, to.z);
        let mut points = vec![raw[0]];
        let mut anchor = 0;
        for i in 2..raw.len() {
            if !self.line_of_sight(nav, min, raw[anchor], raw[i]) {
                points.push(raw[i - 1]);
                anchor = i - 1;
            }
        }
        if raw.len() > 1 {
            points.push(raw[last]);
        }
        let length = points.windows(2).map(|w| (w[1] - w[0]).length()).sum();
        Some(NavPath3d {
            points,
            length,
            visited,
        })
    }

    fn astar(
        &self,
        nav: &NavMesh3d,
        min: DVec3,
        start: u32,
        goal: u32,
    ) -> Option<(Vec<u32>, usize)> {
        let goal_p = Self::center(nav, min, &self.spans[goal as usize]);
        let n = self.spans.len();
        SCRATCH.with_borrow_mut(|s| {
            if s.cost.len() < n {
                s.cost.resize(n, 0.0);
                s.from.resize(n, 0);
                s.stamp.resize(n, 0);
            }
            s.generation = s.generation.wrapping_add(1);
            if s.generation == 0 {
                s.stamp.fill(0);
                s.generation = 1;
            }
            let generation = s.generation;
            let heap = &mut s.heap;
            heap.clear();
            let around = &mut s.around;
            let mut order = 0u32;
            let h0 = (Self::center(nav, min, &self.spans[start as usize]) - goal_p).length();
            s.cost[start as usize] = 0.0;
            s.from[start as usize] = start;
            s.stamp[start as usize] = generation;
            heap.push(Open {
                f: h0,
                h: h0,
                order,
                span: start,
            });
            let mut visited = 0;
            while let Some(Open { f, h, span, .. }) = heap.pop() {
                let g = s.cost[span as usize];
                if f - h > g + 1e-9 {
                    continue;
                }
                visited += 1;
                if span == goal {
                    let mut path = vec![goal];
                    let mut at = goal;
                    while at != start {
                        at = s.from[at as usize];
                        path.push(at);
                    }
                    path.reverse();
                    return Some((path, visited));
                }
                let here = Self::center(nav, min, &self.spans[span as usize]);
                self.neighbors(span, nav.max_climb, around);
                for &next in around.iter() {
                    let p = Self::center(nav, min, &self.spans[next as usize]);
                    let cost = g + (p - here).length();
                    let i = next as usize;
                    if s.stamp[i] != generation || cost < s.cost[i] - 1e-12 {
                        s.stamp[i] = generation;
                        s.cost[i] = cost;
                        s.from[i] = span;
                        let h = (p - goal_p).length() * 1.001;
                        order += 1;
                        heap.push(Open {
                            f: cost + h,
                            h,
                            order,
                            span: next,
                        });
                    }
                }
            }
            None
        })
    }

    /// 디버그 선: 걸을 수 있는 스팬과 +x·+z 이웃을 잇는 선 (최대 `limit`개).
    #[must_use]
    pub fn edges(&self, nav: &NavMesh3d, min: DVec3, limit: usize) -> Vec<(DVec3, DVec3)> {
        let mut out = Vec::new();
        let lift = DVec3::Y * 0.05;
        for s in self.spans.iter().filter(|s| s.walkable) {
            let a = Self::center(nav, min, s) + lift;
            for (dx, dz) in [(1, 0), (0, 1)] {
                if let Some(n) =
                    self.step(i64::from(s.x) + dx, i64::from(s.z) + dz, s.y, nav.max_climb)
                {
                    out.push((a, Self::center(nav, min, &self.spans[n as usize]) + lift));
                    if out.len() >= limit {
                        return out;
                    }
                }
            }
        }
        out
    }
}
