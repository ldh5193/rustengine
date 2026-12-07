//! 볼록 다각형 충돌: 분리축으로 가장 얕은 면을 찾고 맞은편 면을 잘라 접촉점을 만든다 (상자-상자의 일반형).

use glam::DVec2;

use crate::geometry::{ContactPoint, Manifold, closest_on_segment};

/// 다각형 꼭짓점 최대 수.
pub const MAX_POINTS: usize = 8;

/// 반시계 볼록 다각형 (월드 좌표).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Poly {
    /// 꼭짓점 (`count`개만 유효)
    pub points: [DVec2; MAX_POINTS],
    /// 꼭짓점 수
    pub count: usize,
}

fn cross(a: DVec2, b: DVec2) -> f64 {
    a.x * b.y - a.y * b.x
}

impl Poly {
    /// 점들의 볼록 껍질 (반시계, 최대 `MAX_POINTS`개).
    #[must_use]
    pub fn hull(input: &[DVec2]) -> Self {
        let mut pts: Vec<DVec2> = input.iter().copied().take(64).collect();
        pts.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
        pts.dedup_by(|a, b| (*a - *b).length_squared() < 1e-18);
        let mut hull: Vec<DVec2> = Vec::with_capacity(pts.len() * 2);
        for pass in 0..2 {
            let start = hull.len();
            let iter: Box<dyn Iterator<Item = &DVec2>> = if pass == 0 {
                Box::new(pts.iter())
            } else {
                Box::new(pts.iter().rev())
            };
            for &p in iter {
                while hull.len() >= start + 2 {
                    let n = hull.len();
                    if cross(hull[n - 1] - hull[n - 2], p - hull[n - 2]) <= 1e-12 {
                        hull.pop();
                    } else {
                        break;
                    }
                }
                hull.push(p);
            }
            hull.pop();
        }
        let mut out = Self {
            points: [DVec2::ZERO; MAX_POINTS],
            count: hull.len().min(MAX_POINTS),
        };
        out.points[..out.count].copy_from_slice(&hull[..out.count]);
        out
    }

    /// 유효한 꼭짓점.
    #[must_use]
    pub fn vertices(&self) -> &[DVec2] {
        &self.points[..self.count]
    }

    fn edge(&self, i: usize) -> (DVec2, DVec2) {
        (self.points[i], self.points[(i + 1) % self.count])
    }

    fn normal(&self, i: usize) -> DVec2 {
        let (a, b) = self.edge(i);
        let d = b - a;
        DVec2::new(d.y, -d.x).normalize_or(DVec2::X)
    }

    /// 넓이 중심.
    #[must_use]
    pub fn centroid(&self) -> DVec2 {
        let (mut area, mut c) = (0.0, DVec2::ZERO);
        for i in 0..self.count {
            let (a, b) = self.edge(i);
            let w = cross(a, b);
            area += w;
            c += (a + b) * w;
        }
        if area.abs() < 1e-12 {
            let n = self.vertices().len().max(1);
            return self.vertices().iter().copied().sum::<DVec2>()
                / f64::from(u32::try_from(n).unwrap_or(1));
        }
        c / (3.0 * area)
    }

    /// (넓이, `origin` 기준 관성/질량).
    #[must_use]
    pub fn area_and_inertia(&self, origin: DVec2) -> (f64, f64) {
        let (mut area, mut inertia) = (0.0, 0.0);
        for i in 0..self.count {
            let (a, b) = self.edge(i);
            let (a, b) = (a - origin, b - origin);
            let w = cross(a, b);
            area += w * 0.5;
            inertia += w * (a.dot(a) + a.dot(b) + b.dot(b)) / 12.0;
        }
        let area = area.abs();
        (
            area,
            if area > 1e-12 {
                inertia.abs() / area
            } else {
                0.0
            },
        )
    }

    /// 점이 안에 있는지.
    #[must_use]
    pub fn contains(&self, p: DVec2) -> bool {
        (0..self.count).all(|i| self.normal(i).dot(p - self.points[i]) <= 0.0)
    }

    /// 안쪽이면 음수인 거리.
    #[must_use]
    pub fn signed_distance(&self, p: DVec2) -> f64 {
        let inside = (0..self.count)
            .map(|i| self.normal(i).dot(p - self.points[i]))
            .fold(f64::MIN, f64::max);
        if inside <= 0.0 {
            return inside;
        }
        (0..self.count)
            .map(|i| {
                let (a, b) = self.edge(i);
                (p - closest_on_segment(a, b, p)).length()
            })
            .fold(f64::MAX, f64::min)
    }

    fn project(&self, n: DVec2) -> (f64, f64) {
        self.vertices()
            .iter()
            .fold((f64::MAX, f64::MIN), |(lo, hi), p| {
                (lo.min(p.dot(n)), hi.max(p.dot(n)))
            })
    }

    /// 광선과 만나는 거리와 들어간 면의 법선 (출발점이 안이면 거리 0).
    #[must_use]
    pub fn raycast(&self, origin: DVec2, dir: DVec2, max: f64) -> Option<(f64, DVec2)> {
        let (mut enter, mut leave, mut normal) = (0.0_f64, max, -dir);
        for i in 0..self.count {
            let n = self.normal(i);
            let denom = n.dot(dir);
            let dist = n.dot(self.points[i] - origin);
            if denom.abs() < 1e-12 {
                if dist < 0.0 {
                    return None;
                }
                continue;
            }
            let t = dist / denom;
            if denom < 0.0 {
                if t > enter {
                    enter = t;
                    normal = n;
                }
            } else {
                leave = leave.min(t);
            }
            if enter > leave {
                return None;
            }
        }
        Some((enter, normal))
    }
}

/// 다각형-다각형 (법선 a → b).
#[must_use]
pub fn poly_poly(a: &Poly, b: &Poly) -> Option<Manifold> {
    let mut best: Option<(bool, usize, f64)> = None;
    for (from_a, shape, other) in [(true, a, b), (false, b, a)] {
        for i in 0..shape.count {
            let n = shape.normal(i);
            let (lo_s, hi_s) = shape.project(n);
            let (lo_o, hi_o) = other.project(n);
            let overlap = hi_s.min(hi_o) - lo_s.max(lo_o);
            if overlap <= 0.0 {
                return None;
            }
            let separation = other.project(n).0 - hi_s;
            let score = if from_a {
                -separation
            } else {
                -separation * 1.05 + 1e-9
            };
            if best.is_none_or(|(_, _, s)| score < s) {
                best = Some((from_a, i, score));
            }
        }
    }
    let (from_a, index, _) = best?;
    let (reference, incident) = if from_a { (a, b) } else { (b, a) };
    let n = reference.normal(index);
    let (r0, r1) = reference.edge(index);
    let mut inc = 0;
    for i in 1..incident.count {
        if incident.normal(i).dot(n) < incident.normal(inc).dot(n) {
            inc = i;
        }
    }
    let (i0, i1) = incident.edge(inc);
    let mut segment = [i0, i1];
    let t = (r1 - r0).normalize_or(DVec2::X);
    if !clip(&mut segment, -t, -t.dot(r0)) || !clip(&mut segment, t, t.dot(r1)) {
        return None;
    }
    let face = n.dot(r0);
    let mut points = [ContactPoint {
        point: DVec2::ZERO,
        depth: 0.0,
    }; 2];
    let mut count = 0;
    for p in segment {
        let separation = n.dot(p) - face;
        if separation <= 0.0 {
            points[count] = ContactPoint {
                point: p - n * (separation * 0.5),
                depth: -separation,
            };
            count += 1;
        }
    }
    (count > 0).then_some(Manifold {
        normal: if from_a { n } else { -n },
        points,
        count,
    })
}

fn clip(segment: &mut [DVec2; 2], normal: DVec2, offset: f64) -> bool {
    let d0 = normal.dot(segment[0]) - offset;
    let d1 = normal.dot(segment[1]) - offset;
    match (d0 <= 0.0, d1 <= 0.0) {
        (true, true) => true,
        (false, false) => false,
        (inside0, _) => {
            let cut = segment[0] + (segment[1] - segment[0]) * (d0 / (d0 - d1));
            if inside0 {
                segment[1] = cut;
            } else {
                segment[0] = cut;
            }
            true
        }
    }
}

/// 다각형-원 (법선 다각형 → 원).
#[must_use]
pub fn poly_circle(poly: &Poly, center: DVec2, radius: f64) -> Option<Manifold> {
    let distance = poly.signed_distance(center);
    if distance > radius {
        return None;
    }
    if distance <= 0.0 {
        let (i, gap) = (0..poly.count)
            .map(|i| (i, poly.normal(i).dot(center - poly.points[i])))
            .max_by(|a, b| a.1.total_cmp(&b.1))?;
        let normal = poly.normal(i);
        return Some(single(normal, center - normal * radius, radius - gap));
    }
    let closest = (0..poly.count)
        .map(|i| {
            let (a, b) = poly.edge(i);
            closest_on_segment(a, b, center)
        })
        .min_by(|a, b| {
            (*a - center)
                .length_squared()
                .total_cmp(&(*b - center).length_squared())
        })?;
    let normal = (center - closest).normalize_or(DVec2::Y);
    Some(single(normal, closest, radius - distance))
}

fn single(normal: DVec2, point: DVec2, depth: f64) -> Manifold {
    Manifold {
        normal,
        points: [
            ContactPoint { point, depth },
            ContactPoint {
                point: DVec2::ZERO,
                depth: 0.0,
            },
        ],
        count: 1,
    }
}
