//! 격자 길찾기: A* (8방향, 모서리 가로지르기 금지) + 시야 직선으로 다듬기.

use std::cmp::Ordering;
use std::collections::BinaryHeap;

use glam::DVec2;

/// 막힌 칸 격자. 원점 = 칸 (0, 0)의 왼쪽 위, 칸 (x, y)는 오른쪽·아래로.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NavGrid {
    /// 너비 (칸)
    pub width: usize,
    /// 높이 (칸)
    pub height: usize,
    /// 왼쪽 위 (월드)
    pub origin: DVec2,
    /// 칸 크기 (월드)
    pub cell: DVec2,
    /// 행 우선 막힘
    pub blocked: Vec<bool>,
}

/// 찾은 길.
#[derive(Debug, Clone, PartialEq)]
pub struct NavPath {
    /// 거쳐 갈 점 (월드, 출발점 제외, 마지막 = 목표)
    pub points: Vec<DVec2>,
    /// 길이 (월드)
    pub length: f64,
    /// 열어 본 칸 수
    pub explored: usize,
}

#[derive(Clone, Copy, PartialEq)]
struct Open {
    f: f64,
    h: f64,
    order: usize,
    cell: usize,
}

impl Eq for Open {}

impl Ord for Open {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .f
            .total_cmp(&self.f)
            .then(other.h.total_cmp(&self.h))
            .then(other.order.cmp(&self.order))
    }
}

impl PartialOrd for Open {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// 길찾기 작업 배열. 칸마다 `seen == stamp`일 때만 값이 유효해서 매번 지우지 않는다.
#[derive(Default)]
struct Scratch {
    stamp: u32,
    seen: Vec<u32>,
    cost_to: Vec<f64>,
    came: Vec<usize>,
    closed: Vec<bool>,
    heap: BinaryHeap<Open>,
}

impl Scratch {
    fn reset(&mut self, count: usize) {
        if self.seen.len() < count {
            self.seen.resize(count, 0);
            self.cost_to.resize(count, f64::INFINITY);
            self.came.resize(count, usize::MAX);
            self.closed.resize(count, false);
        }
        self.heap.clear();
        self.stamp = self.stamp.wrapping_add(1);
        if self.stamp == 0 {
            self.seen.fill(0);
            self.stamp = 1;
        }
    }
}

thread_local! {
    static SCRATCH: std::cell::RefCell<Scratch> = std::cell::RefCell::new(Scratch::default());
}

const DIRS: [(i64, i64); 8] = [
    (1, 0),
    (-1, 0),
    (0, 1),
    (0, -1),
    (1, 1),
    (1, -1),
    (-1, 1),
    (-1, -1),
];

impl NavGrid {
    /// 월드 점의 칸 (격자 밖이면 `None`).
    #[must_use]
    pub fn cell_at(&self, p: DVec2) -> Option<(usize, usize)> {
        let x = (p.x - self.origin.x) / self.cell.x;
        let y = (self.origin.y - p.y) / self.cell.y;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "0 이상, 격자 안만"
        )]
        let (cx, cy) = (x.floor() as usize, y.floor() as usize);
        (x >= 0.0 && y >= 0.0 && cx < self.width && cy < self.height).then_some((cx, cy))
    }

    /// 칸 가운데 (월드).
    #[must_use]
    pub fn center(&self, x: usize, y: usize) -> DVec2 {
        #[expect(
            clippy::cast_precision_loss,
            reason = "칸 좌표는 f32·f64가 정확히 담는 작은 정수"
        )]
        let (x, y) = (x as f64, y as f64);
        DVec2::new(
            self.origin.x + (x + 0.5) * self.cell.x,
            self.origin.y - (y + 0.5) * self.cell.y,
        )
    }

    /// 막혔는지 (밖은 막힘).
    #[must_use]
    pub fn is_blocked(&self, x: i64, y: i64) -> bool {
        let (Ok(x), Ok(y)) = (usize::try_from(x), usize::try_from(y)) else {
            return true;
        };
        x >= self.width || y >= self.height || self.blocked[y * self.width + x]
    }

    /// `from` → `to` 길. 출발·목표가 막혔거나 갈 수 없으면 `None`.
    #[must_use]
    pub fn find_path(&self, from: DVec2, to: DVec2) -> Option<NavPath> {
        let start = self.cell_at(from)?;
        let goal = self.cell_at(to)?;
        let index = |(x, y): (usize, usize)| y * self.width + x;
        if self.blocked[index(start)] || self.blocked[index(goal)] {
            return None;
        }
        let count = self.width * self.height;
        SCRATCH.with_borrow_mut(|scratch| self.search(scratch, count, start, goal, from, to))
    }

    fn search(
        &self,
        scratch: &mut Scratch,
        count: usize,
        start: (usize, usize),
        goal: (usize, usize),
        from: DVec2,
        to: DVec2,
    ) -> Option<NavPath> {
        let index = |(x, y): (usize, usize)| y * self.width + x;
        scratch.reset(count);
        let Scratch {
            stamp,
            seen,
            cost_to,
            came,
            closed,
            heap,
        } = scratch;
        let stamp = *stamp;
        // 8방향 격자는 최단 길이 같은 길이 많아 넓게 퍼진다 — 추정치를 조금 키워 한쪽으로 몬다 (길이 손해 ≤ 0.1%).
        let guess = |c: usize| {
            let (x, y) = (c % self.width, c / self.width);
            #[expect(clippy::cast_precision_loss, reason = "칸 거리")]
            let (dx, dy) = (x.abs_diff(goal.0) as f64, y.abs_diff(goal.1) as f64);
            (dx.max(dy) + (std::f64::consts::SQRT_2 - 1.0) * dx.min(dy)) * 1.001
        };
        let known = |seen: &[u32], c: usize| seen[c] == stamp;
        let (first, last) = (index(start), index(goal));
        seen[first] = stamp;
        cost_to[first] = 0.0;
        closed[first] = false;
        heap.push(Open {
            f: guess(first),
            h: guess(first),
            order: 0,
            cell: first,
        });
        let mut order = 0;
        let mut explored = 0;
        while let Some(Open { cell, .. }) = heap.pop() {
            if known(seen, cell) && closed[cell] {
                continue;
            }
            closed[cell] = true;
            explored += 1;
            if cell == last {
                break;
            }
            #[expect(clippy::cast_possible_wrap, reason = "격자 크기는 i64에 들어간다")]
            let (x, y) = ((cell % self.width) as i64, (cell / self.width) as i64);
            for (dx, dy) in DIRS {
                let (nx, ny) = (x + dx, y + dy);
                if self.is_blocked(nx, ny) {
                    continue;
                }
                if dx != 0 && dy != 0 && (self.is_blocked(x + dx, y) || self.is_blocked(x, y + dy))
                {
                    continue;
                }
                #[expect(
                    clippy::cast_sign_loss,
                    clippy::cast_possible_truncation,
                    reason = "막히지 않은 칸 = 격자 안 (0 이상, 너비·높이 미만)"
                )]
                let next = ny as usize * self.width + nx as usize;
                let step = if dx != 0 && dy != 0 {
                    std::f64::consts::SQRT_2
                } else {
                    1.0
                };
                let cost = cost_to[cell] + step;
                if !known(seen, next) {
                    seen[next] = stamp;
                    cost_to[next] = f64::INFINITY;
                    closed[next] = false;
                }
                if cost < cost_to[next] {
                    cost_to[next] = cost;
                    came[next] = cell;
                    order += 1;
                    heap.push(Open {
                        f: cost + guess(next),
                        h: guess(next),
                        order,
                        cell: next,
                    });
                }
            }
        }
        if !known(seen, last) || !closed[last] {
            return None;
        }
        let mut cells = vec![last];
        while let Some(&c) = cells.last() {
            if c == first {
                break;
            }
            cells.push(came[c]);
        }
        cells.reverse();
        Some(self.finish(&cells, from, to, explored))
    }

    /// 칸 경로 → 다듬은 점들·길이 (마지막 점 = 정확한 목표).
    fn finish(&self, cells: &[usize], from: DVec2, to: DVec2, explored: usize) -> NavPath {
        let mut points = self.pull(cells, from);
        if let Some(last) = points.last_mut() {
            *last = to;
        } else {
            points.push(to);
        }
        let mut length = 0.0;
        let mut at = from;
        for p in &points {
            length += at.distance(*p);
            at = *p;
        }
        NavPath {
            points,
            length,
            explored,
        }
    }

    /// 칸 경로를 시야가 닿는 곳까지 건너뛰어 꺾이는 점만 남긴다 (가장 먼 곳을 이분 탐색).
    fn pull(&self, cells: &[usize], from: DVec2) -> Vec<DVec2> {
        let point = |c: usize| self.center(c % self.width, c / self.width);
        let mut out = Vec::new();
        let mut anchor = from;
        let mut i = 1;
        while i < cells.len() {
            let last = cells.len() - 1;
            let far = if self.clear(anchor, point(cells[last])) {
                last
            } else {
                let (mut seen, mut hidden) = (i, last);
                while hidden - seen > 1 {
                    let mid = usize::midpoint(seen, hidden);
                    if self.clear(anchor, point(cells[mid])) {
                        seen = mid;
                    } else {
                        hidden = mid;
                    }
                }
                seen
            };
            anchor = point(cells[far]);
            out.push(anchor);
            i = far + 1;
        }
        out
    }

    /// 두 점 사이 직선이 막힌 칸을 지나지 않는지 (칸 크기의 1/4 간격으로 표본).
    #[must_use]
    pub fn clear(&self, from: DVec2, to: DVec2) -> bool {
        let span = (to - from) / self.cell;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "표본 수"
        )]
        let steps = (span.length() * 4.0).ceil().max(1.0) as usize;
        (0..=steps).all(|i| {
            #[expect(clippy::cast_precision_loss, reason = "표본 번호")]
            let point = from + (to - from) * (i as f64 / steps as f64);
            let x = ((point.x - self.origin.x) / self.cell.x).floor();
            let y = ((self.origin.y - point.y) / self.cell.y).floor();
            #[expect(
                clippy::cast_possible_truncation,
                reason = "내림한 칸 좌표, 범위 밖은 as가 i64 끝값으로 자른다"
            )]
            !self.is_blocked(x as i64, y as i64)
        })
    }
}
