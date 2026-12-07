//! 2D 도형 계산: 경계 상자, 겹침 판정(접촉점·법선·깊이), 광선 판정.
//! 결정성을 위해 f64 사칙연산과 `sqrt`만 쓴다. 회전은 x축 방향 벡터 `(cos, sin)`으로 든다.

use glam::DVec2;

use crate::polygon::{Poly, poly_circle, poly_poly};

/// 월드 좌표의 도형.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WorldShape {
    /// 원
    Circle {
        /// 중심
        center: DVec2,
        /// 반지름
        radius: f64,
    },
    /// 볼록 다각형 (반시계)
    Polygon {
        /// 꼭짓점
        poly: Poly,
    },
    /// 회전한 상자 (OBB)
    Box {
        /// 중심
        center: DVec2,
        /// 상자의 x축 방향 (단위 벡터, `(cos, sin)`)
        axis: DVec2,
        /// 반 크기
        half: DVec2,
    },
    /// 캡슐 (선분 + 반지름)
    Capsule {
        /// 선분 한쪽 끝
        a: DVec2,
        /// 선분 다른 끝
        b: DVec2,
        /// 반지름
        radius: f64,
    },
}

/// 선분 위에서 점에 가장 가까운 점.
#[must_use]
pub fn closest_on_segment(a: DVec2, b: DVec2, point: DVec2) -> DVec2 {
    let ab = b - a;
    let len2 = ab.length_squared();
    if len2 <= 1e-24 {
        return a;
    }
    a + ab * ((point - a).dot(ab) / len2).clamp(0.0, 1.0)
}

/// 볼록 함수 `f`의 [0, 1] 최솟값 위치 (황금 분할, 결정적).
fn minimize(f: impl Fn(f64) -> f64) -> f64 {
    const R: f64 = 0.618_033_988_749_894_8;
    let (mut lo, mut hi) = (0.0, 1.0);
    let mut x1 = hi - R * (hi - lo);
    let mut x2 = lo + R * (hi - lo);
    let (mut f1, mut f2) = (f(x1), f(x2));
    for _ in 0..48 {
        if f1 <= f2 {
            hi = x2;
            x2 = x1;
            f2 = f1;
            x1 = hi - R * (hi - lo);
            f1 = f(x1);
        } else {
            lo = x1;
            x1 = x2;
            f1 = f2;
            x2 = lo + R * (hi - lo);
            f2 = f(x2);
        }
    }
    let mid = f64::midpoint(lo, hi);
    [0.0, mid, 1.0]
        .into_iter()
        .fold((mid, f64::INFINITY), |(bt, bv), t| {
            let v = f(t);
            if v < bv { (t, v) } else { (bt, bv) }
        })
        .0
}

/// 축 정렬 경계 상자.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Aabb {
    /// 최소 모서리
    pub min: DVec2,
    /// 최대 모서리
    pub max: DVec2,
}

impl Aabb {
    /// 겹치는지 (닿기만 해도 참).
    #[must_use]
    pub fn overlaps(&self, other: &Self) -> bool {
        self.min.x <= other.max.x
            && other.min.x <= self.max.x
            && self.min.y <= other.max.y
            && other.min.y <= self.max.y
    }
}

fn perp(v: DVec2) -> DVec2 {
    DVec2::new(-v.y, v.x)
}

impl WorldShape {
    /// 중심.
    #[must_use]
    pub fn center(&self) -> DVec2 {
        match *self {
            Self::Circle { center, .. } | Self::Box { center, .. } => center,
            Self::Capsule { a, b, .. } => (a + b) * 0.5,
            Self::Polygon { poly } => poly.centroid(),
        }
    }

    /// `delta`만큼 옮긴 도형.
    #[must_use]
    pub fn translated(&self, delta: DVec2) -> Self {
        match *self {
            Self::Circle { center, radius } => Self::Circle {
                center: center + delta,
                radius,
            },
            Self::Box { center, axis, half } => Self::Box {
                center: center + delta,
                axis,
                half,
            },
            Self::Capsule { a, b, radius } => Self::Capsule {
                a: a + delta,
                b: b + delta,
                radius,
            },
            Self::Polygon { mut poly } => {
                for p in &mut poly.points[..poly.count] {
                    *p += delta;
                }
                Self::Polygon { poly }
            }
        }
    }

    /// 가장 얇은 쪽 반 두께 (빠른 물체 검사 간격).
    #[must_use]
    pub fn thinnest(&self) -> f64 {
        match *self {
            Self::Circle { radius, .. } | Self::Capsule { radius, .. } => radius,
            Self::Box { half, .. } => half.x.min(half.y),
            Self::Polygon { poly } => {
                let c = poly.centroid();
                -poly.signed_distance(c)
            }
        }
    }

    /// 다각형으로 (상자·다각형만).
    #[must_use]
    pub fn as_poly(&self) -> Option<Poly> {
        match *self {
            Self::Polygon { poly } => Some(poly),
            Self::Box { .. } => self.corners().map(|c| Poly::hull(&c)),
            _ => None,
        }
    }

    /// 경계 상자.
    #[must_use]
    pub fn aabb(&self) -> Aabb {
        match *self {
            Self::Circle { center, radius } => Aabb {
                min: center - DVec2::splat(radius),
                max: center + DVec2::splat(radius),
            },
            Self::Box { center, axis, half } => {
                let y = perp(axis);
                let extent = DVec2::new(
                    (axis.x * half.x).abs() + (y.x * half.y).abs(),
                    (axis.y * half.x).abs() + (y.y * half.y).abs(),
                );
                Aabb {
                    min: center - extent,
                    max: center + extent,
                }
            }
            Self::Capsule { a, b, radius } => Aabb {
                min: a.min(b) - DVec2::splat(radius),
                max: a.max(b) + DVec2::splat(radius),
            },
            Self::Polygon { poly } => Aabb {
                min: poly
                    .vertices()
                    .iter()
                    .copied()
                    .fold(DVec2::splat(f64::MAX), DVec2::min),
                max: poly
                    .vertices()
                    .iter()
                    .copied()
                    .fold(DVec2::splat(f64::MIN), DVec2::max),
            },
        }
    }

    /// 점이 안에 있는지.
    #[must_use]
    pub fn contains(&self, point: DVec2) -> bool {
        match *self {
            Self::Circle { center, radius } => (point - center).length_squared() <= radius * radius,
            Self::Box { center, axis, half } => {
                let d = point - center;
                d.dot(axis).abs() <= half.x && d.dot(perp(axis)).abs() <= half.y
            }
            Self::Capsule { a, b, radius } => {
                (point - closest_on_segment(a, b, point)).length_squared() <= radius * radius
            }
            Self::Polygon { poly } => poly.contains(point),
        }
    }

    /// 캡슐의 몸통 상자 (양 끝 원을 뺀 부분).
    fn capsule_body(a: DVec2, b: DVec2, radius: f64) -> Self {
        let d = b - a;
        let len = d.length();
        let along = if len > 1e-12 { d / len } else { DVec2::Y };
        Self::Box {
            center: (a + b) * 0.5,
            axis: DVec2::new(along.y, -along.x),
            half: DVec2::new(radius, len * 0.5),
        }
    }

    /// 꼭짓점 4개 (상자만, 반시계). 디버그 그리기용.
    #[must_use]
    pub fn corners(&self) -> Option<[DVec2; 4]> {
        match *self {
            Self::Circle { .. } | Self::Capsule { .. } | Self::Polygon { .. } => None,
            Self::Box { center, axis, half } => {
                let x = axis * half.x;
                let y = perp(axis) * half.y;
                Some([
                    center - x - y,
                    center + x - y,
                    center + x + y,
                    center - x + y,
                ])
            }
        }
    }
}

/// 접촉점 하나.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContactPoint {
    /// 월드 위치
    pub point: DVec2,
    /// 파고든 깊이 (양수)
    pub depth: f64,
}

/// 두 도형의 접촉 정보. 법선은 a → b 방향.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Manifold {
    /// 단위 법선 (a → b)
    pub normal: DVec2,
    /// 접촉점 (1~2개, `count`개만 유효)
    pub points: [ContactPoint; 2],
    /// 유효한 접촉점 수
    pub count: usize,
}

impl Manifold {
    fn single(normal: DVec2, point: DVec2, depth: f64) -> Self {
        let p = ContactPoint { point, depth };
        Self {
            normal,
            points: [p, p],
            count: 1,
        }
    }

    /// 가장 깊은 깊이.
    #[must_use]
    pub fn depth(&self) -> f64 {
        self.points[..self.count]
            .iter()
            .map(|p| p.depth)
            .fold(0.0, f64::max)
    }

    /// 대표 접촉점 (가장 깊은 점).
    #[must_use]
    pub fn point(&self) -> DVec2 {
        if self.count == 2 && self.points[1].depth > self.points[0].depth {
            self.points[1].point
        } else {
            self.points[0].point
        }
    }

    /// a와 b를 바꾼 결과 (법선 반대).
    #[must_use]
    pub fn flipped(mut self) -> Self {
        self.normal = -self.normal;
        self
    }
}

/// 두 도형이 겹치면 접촉 정보.
#[must_use]
pub fn collide(a: &WorldShape, b: &WorldShape) -> Option<Manifold> {
    if matches!(a, WorldShape::Polygon { .. }) || matches!(b, WorldShape::Polygon { .. }) {
        return collide_polygon(a, b);
    }
    match (*a, *b) {
        (
            WorldShape::Circle {
                center: ca,
                radius: ra,
            },
            WorldShape::Circle {
                center: cb,
                radius: rb,
            },
        ) => circle_circle(ca, ra, cb, rb),
        (WorldShape::Circle { center, radius }, WorldShape::Box { .. }) => {
            box_circle(b, center, radius).map(Manifold::flipped)
        }
        (WorldShape::Box { .. }, WorldShape::Circle { center, radius }) => {
            box_circle(a, center, radius)
        }
        (WorldShape::Box { .. }, WorldShape::Box { .. }) => box_box(a, b),
        (WorldShape::Capsule { a: p, b: q, radius }, WorldShape::Circle { center, radius: rc }) => {
            circle_circle(closest_on_segment(p, q, center), radius, center, rc)
        }
        (WorldShape::Circle { center, radius: rc }, WorldShape::Capsule { a: p, b: q, radius }) => {
            circle_circle(center, rc, closest_on_segment(p, q, center), radius)
        }
        (WorldShape::Box { .. }, WorldShape::Capsule { a: p, b: q, radius }) => {
            box_capsule(a, p, q, radius)
        }
        (WorldShape::Capsule { a: p, b: q, radius }, WorldShape::Box { .. }) => {
            box_capsule(b, p, q, radius).map(Manifold::flipped)
        }
        (
            WorldShape::Capsule {
                a: p0,
                b: p1,
                radius: ra,
            },
            WorldShape::Capsule {
                a: q0,
                b: q1,
                radius: rb,
            },
        ) => {
            let at = |t: f64| p0.lerp(p1, t);
            let t = minimize(|t| (at(t) - closest_on_segment(q0, q1, at(t))).length_squared());
            let p = at(t);
            circle_circle(p, ra, closest_on_segment(q0, q1, p), rb)
        }
        (WorldShape::Polygon { .. }, _) | (_, WorldShape::Polygon { .. }) => collide_polygon(a, b),
    }
}

/// 다각형이 낀 쌍 (상자는 다각형으로 본다).
fn collide_polygon(a: &WorldShape, b: &WorldShape) -> Option<Manifold> {
    match (*a, *b) {
        (WorldShape::Circle { center, radius }, _) => {
            poly_circle(&b.as_poly()?, center, radius).map(Manifold::flipped)
        }
        (_, WorldShape::Circle { center, radius }) => poly_circle(&a.as_poly()?, center, radius),
        (WorldShape::Capsule { a: p, b: q, radius }, _) => {
            poly_capsule(&b.as_poly()?, p, q, radius).map(Manifold::flipped)
        }
        (_, WorldShape::Capsule { a: p, b: q, radius }) => {
            poly_capsule(&a.as_poly()?, p, q, radius)
        }
        _ => poly_poly(&a.as_poly()?, &b.as_poly()?),
    }
}

/// 다각형-캡슐: 선분에서 다각형에 가장 가까운 점을 원으로 본다.
fn poly_capsule(poly: &Poly, p: DVec2, q: DVec2, radius: f64) -> Option<Manifold> {
    let t = minimize(|t| poly.signed_distance(p.lerp(q, t)));
    poly_circle(poly, p.lerp(q, t), radius)
}

/// 상자 안쪽이면 음수인 거리.
fn box_signed_distance(shape: &WorldShape, point: DVec2) -> f64 {
    let WorldShape::Box { center, axis, half } = *shape else {
        return 0.0;
    };
    let d = point - center;
    let local = DVec2::new(d.dot(axis), d.dot(perp(axis))).abs() - half;
    let outside = local.max(DVec2::ZERO).length();
    outside + local.x.max(local.y).min(0.0)
}

/// 상자-캡슐: 선분에서 상자에 가장 가까운 점을 원으로 보고, 두 끝이 같은 면에 닿으면 접촉점 둘.
fn box_capsule(shape: &WorldShape, p: DVec2, q: DVec2, radius: f64) -> Option<Manifold> {
    let t = minimize(|t| box_signed_distance(shape, p.lerp(q, t)));
    let mut best = box_circle(shape, p.lerp(q, t), radius)?;
    let ends = [box_circle(shape, p, radius), box_circle(shape, q, radius)];
    if let [Some(e0), Some(e1)] = ends
        && e0.normal.dot(e1.normal) > 0.999
        && e0.normal.dot(best.normal) > 0.999
    {
        best.points = [e0.points[0], e1.points[0]];
        best.count = 2;
    }
    Some(best)
}

fn circle_circle(ca: DVec2, ra: f64, cb: DVec2, rb: f64) -> Option<Manifold> {
    let d = cb - ca;
    let reach = ra + rb;
    let dist2 = d.length_squared();
    if dist2 > reach * reach {
        return None;
    }
    let dist = dist2.sqrt();
    let normal = if dist > 1e-12 { d / dist } else { DVec2::X };
    let depth = reach - dist;
    Some(Manifold::single(
        normal,
        ca + normal * (ra - depth * 0.5),
        depth,
    ))
}

fn box_circle(shape: &WorldShape, center: DVec2, radius: f64) -> Option<Manifold> {
    let WorldShape::Box {
        center: bc,
        axis,
        half,
    } = *shape
    else {
        return None;
    };
    let y = perp(axis);
    let d = center - bc;
    let local = DVec2::new(d.dot(axis), d.dot(y));
    let closest = local.clamp(-half, half);
    let to_world = |v: DVec2| axis * v.x + y * v.y;
    if closest == local {
        // 원의 중심이 상자 안: 가장 얕은 면으로 밀어낸다
        let gap = half - local.abs();
        let (normal_local, depth) = if gap.x < gap.y {
            (DVec2::new(local.x.signum(), 0.0), gap.x + radius)
        } else {
            (DVec2::new(0.0, local.y.signum()), gap.y + radius)
        };
        let normal = to_world(normal_local);
        return Some(Manifold::single(normal, center - normal * radius, depth));
    }
    let offset = local - closest;
    let dist2 = offset.length_squared();
    if dist2 > radius * radius {
        return None;
    }
    let dist = dist2.sqrt();
    let normal = to_world(offset / dist);
    Some(Manifold::single(
        normal,
        bc + to_world(closest),
        radius - dist,
    ))
}

/// 상자의 한 축으로 본 겹침.
fn overlap_on(n: DVec2, d: DVec2, a: (DVec2, DVec2), b: (DVec2, DVec2)) -> f64 {
    let radius = |(axis, half): (DVec2, DVec2)| {
        (axis.dot(n) * half.x).abs() + (perp(axis).dot(n) * half.y).abs()
    };
    radius(a) + radius(b) - d.dot(n).abs()
}

/// 상자-상자: 분리축으로 가장 얕은 축을 찾고 면을 잘라 접촉점 1~2개를 만든다.
#[expect(
    clippy::many_single_char_names,
    reason = "기하 공식의 관례 이름 (a, b, d = 중심 차, n = 법선, t = 접선)"
)]
fn box_box(a: &WorldShape, b: &WorldShape) -> Option<Manifold> {
    let (
        WorldShape::Box {
            center: ca,
            axis: ax,
            half: ha,
        },
        WorldShape::Box {
            center: cb,
            axis: bx,
            half: hb,
        },
    ) = (*a, *b)
    else {
        return None;
    };
    let d = cb - ca;
    let shape_a = (ax, ha);
    let shape_b = (bx, hb);
    let candidates = [
        (ax, true, ha.x, ha.y),
        (perp(ax), true, ha.y, ha.x),
        (bx, false, hb.x, hb.y),
        (perp(bx), false, hb.y, hb.x),
    ];
    let mut best: Option<(usize, f64)> = None;
    for (index, (axis, from_a, ..)) in candidates.iter().enumerate() {
        let overlap = overlap_on(*axis, d, shape_a, shape_b);
        if overlap <= 0.0 {
            return None;
        }
        // a의 면을 조금 더 선호한다 (기준 면이 프레임마다 바뀌어 떨리는 것을 막음).
        let score = if *from_a {
            overlap
        } else {
            overlap * 1.05 + 1e-9
        };
        if best.is_none_or(|(_, s)| score < s) {
            best = Some((index, score));
        }
    }
    let (index, _) = best?;
    let (axis, from_a, half_n, half_t) = candidates[index];
    let (ref_center, inc_center, inc_axis, inc_half) = if from_a {
        (ca, cb, bx, hb)
    } else {
        (cb, ca, ax, ha)
    };
    let n = if (inc_center - ref_center).dot(axis) >= 0.0 {
        axis
    } else {
        -axis
    };
    let t = perp(n);

    let faces = [
        (inc_axis, inc_half.x, perp(inc_axis), inc_half.y),
        (-inc_axis, inc_half.x, perp(inc_axis), inc_half.y),
        (perp(inc_axis), inc_half.y, inc_axis, inc_half.x),
        (-perp(inc_axis), inc_half.y, inc_axis, inc_half.x),
    ];
    let mut incident = faces[0];
    for face in &faces[1..] {
        if face.0.dot(n) < incident.0.dot(n) {
            incident = *face;
        }
    }
    let (face_normal, face_half, face_tangent, tangent_half) = incident;
    let mid = inc_center + face_normal * face_half;
    let mut segment = [
        mid - face_tangent * tangent_half,
        mid + face_tangent * tangent_half,
    ];

    let side = t.dot(ref_center);
    if !clip(&mut segment, -t, -side + half_t) || !clip(&mut segment, t, side + half_t) {
        return None;
    }

    let face_offset = n.dot(ref_center) + half_n;
    let mut points = [ContactPoint {
        point: DVec2::ZERO,
        depth: 0.0,
    }; 2];
    let mut count = 0;
    for p in segment {
        let separation = n.dot(p) - face_offset;
        if separation <= 0.0 {
            points[count] = ContactPoint {
                point: p - n * (separation * 0.5),
                depth: -separation,
            };
            count += 1;
        }
    }
    if count == 0 {
        return None;
    }
    Some(Manifold {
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

/// 광선이 도형에 닿은 결과.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RayHit {
    /// 출발점에서의 거리
    pub distance: f64,
    /// 닿은 점
    pub point: DVec2,
    /// 닿은 면의 바깥 법선 (출발점이 안에 있으면 광선 반대 방향)
    pub normal: DVec2,
}

/// 광선(출발점 `origin`, 단위 방향 `dir`, 최대 거리 `max`)과 도형. 출발점이 안이면 거리 0.
#[must_use]
pub fn raycast(shape: &WorldShape, origin: DVec2, dir: DVec2, max: f64) -> Option<RayHit> {
    if shape.contains(origin) {
        return Some(RayHit {
            distance: 0.0,
            point: origin,
            normal: -dir,
        });
    }
    let hit = |distance: f64, normal: DVec2| {
        (distance <= max).then_some(RayHit {
            distance,
            point: origin + dir * distance,
            normal,
        })
    };
    match *shape {
        WorldShape::Circle { center, radius } => {
            let m = origin - center;
            let b = m.dot(dir);
            let c = m.length_squared() - radius * radius;
            if b > 0.0 {
                return None;
            }
            let disc = b * b - c;
            if disc < 0.0 {
                return None;
            }
            let distance = -b - disc.sqrt();
            let point = origin + dir * distance;
            hit(distance, (point - center) / radius)
        }
        WorldShape::Box { center, axis, half } => {
            let y = perp(axis);
            let d = origin - center;
            let local_origin = DVec2::new(d.dot(axis), d.dot(y));
            let local_dir = DVec2::new(dir.dot(axis), dir.dot(y));
            let mut enter = f64::NEG_INFINITY;
            let mut exit = f64::INFINITY;
            let mut normal = DVec2::ZERO;
            for (o, v, h, world_axis) in [
                (local_origin.x, local_dir.x, half.x, axis),
                (local_origin.y, local_dir.y, half.y, y),
            ] {
                if v.abs() < 1e-12 {
                    if o.abs() > h {
                        return None;
                    }
                    continue;
                }
                let t1 = (-h - o) / v;
                let t2 = (h - o) / v;
                let (near, far, side) = if t1 < t2 {
                    (t1, t2, -world_axis)
                } else {
                    (t2, t1, world_axis)
                };
                if near > enter {
                    enter = near;
                    normal = side;
                }
                exit = exit.min(far);
            }
            if enter > exit || enter < 0.0 {
                return None;
            }
            hit(enter, normal)
        }
        WorldShape::Capsule { a, b, radius } => [
            WorldShape::Circle { center: a, radius },
            WorldShape::Circle { center: b, radius },
            WorldShape::capsule_body(a, b, radius),
        ]
        .iter()
        .filter_map(|part| raycast(part, origin, dir, max))
        .min_by(|x, y| x.distance.total_cmp(&y.distance)),
        WorldShape::Polygon { poly } => {
            poly.raycast(origin, dir, max)
                .map(|(distance, normal)| RayHit {
                    distance,
                    point: origin + dir * distance,
                    normal,
                })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn circle(x: f64, y: f64, r: f64) -> WorldShape {
        WorldShape::Circle {
            center: DVec2::new(x, y),
            radius: r,
        }
    }

    fn square(x: f64, y: f64, h: f64) -> WorldShape {
        WorldShape::Box {
            center: DVec2::new(x, y),
            axis: DVec2::X,
            half: DVec2::splat(h),
        }
    }

    fn close(a: DVec2, b: DVec2) -> bool {
        (a - b).length() < 1e-9
    }

    #[test]
    fn circles() {
        let m = collide(&circle(0.0, 0.0, 2.0), &circle(3.0, 0.0, 2.0)).unwrap();
        assert!(close(m.normal, DVec2::X));
        assert!((m.depth() - 1.0).abs() < 1e-12);
        assert!(close(m.point(), DVec2::new(1.5, 0.0)));
        assert!(collide(&circle(0.0, 0.0, 1.0), &circle(3.0, 0.0, 1.0)).is_none());
    }

    #[test]
    fn circle_and_box_both_orders() {
        let m = collide(&square(0.0, 0.0, 1.0), &circle(0.0, 1.5, 1.0)).unwrap();
        assert!(close(m.normal, DVec2::Y));
        assert!((m.depth() - 0.5).abs() < 1e-12);
        let flipped = collide(&circle(0.0, 1.5, 1.0), &square(0.0, 0.0, 1.0)).unwrap();
        assert!(close(flipped.normal, -DVec2::Y));
        let inside = collide(&square(0.0, 0.0, 2.0), &circle(1.5, 0.0, 1.0)).unwrap();
        assert!(close(inside.normal, DVec2::X));
        assert!((inside.depth() - 1.5).abs() < 1e-12);
    }

    #[test]
    fn boxes_resting_give_two_points() {
        let floor = WorldShape::Box {
            center: DVec2::new(0.0, -1.0),
            axis: DVec2::X,
            half: DVec2::new(10.0, 1.0),
        };
        let crate_ = square(0.0, 0.9, 1.0);
        let m = collide(&floor, &crate_).unwrap();
        assert!(close(m.normal, DVec2::Y), "{m:?}");
        assert_eq!(m.count, 2);
        for p in &m.points {
            assert!((p.depth - 0.1).abs() < 1e-9, "{m:?}");
        }
        let xs = [m.points[0].point.x, m.points[1].point.x];
        assert!(xs.contains(&-1.0) && xs.contains(&1.0), "{xs:?}");
        let back = collide(&crate_, &floor).unwrap();
        assert!(close(back.normal, -DVec2::Y));
        assert!(collide(&floor, &square(0.0, 1.5, 0.4)).is_none());
    }

    #[test]
    fn rotated_box_corner_contact() {
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let diamond = WorldShape::Box {
            center: DVec2::new(0.0, 1.3),
            axis: DVec2::new(s, s),
            half: DVec2::splat(1.0),
        };
        let floor = square(0.0, -5.0, 5.0);
        let m = collide(&floor, &diamond).unwrap();
        assert!(close(m.normal, DVec2::Y), "{m:?}");
        assert_eq!(m.count, 1, "{m:?}");
        let depth = std::f64::consts::SQRT_2 - 1.3;
        assert!((m.depth() - depth).abs() < 1e-9, "{m:?}");
    }

    #[test]
    fn rays() {
        let hit = raycast(&circle(5.0, 0.0, 1.0), DVec2::ZERO, DVec2::X, 100.0).unwrap();
        assert!((hit.distance - 4.0).abs() < 1e-12);
        assert!(close(hit.normal, -DVec2::X));
        assert!(raycast(&circle(5.0, 0.0, 1.0), DVec2::ZERO, DVec2::X, 3.0).is_none());
        assert!(raycast(&circle(5.0, 0.0, 1.0), DVec2::ZERO, -DVec2::X, 100.0).is_none());
        let hit = raycast(&square(0.0, 5.0, 1.0), DVec2::ZERO, DVec2::Y, 100.0).unwrap();
        assert!((hit.distance - 4.0).abs() < 1e-12);
        assert!(close(hit.normal, -DVec2::Y));
        let inside = raycast(&square(0.0, 0.0, 1.0), DVec2::ZERO, DVec2::Y, 100.0).unwrap();
        assert!(inside.distance.abs() < 1e-12);
    }

    #[test]
    fn capsule_against_every_shape() {
        let pill = WorldShape::Capsule {
            a: DVec2::new(0.0, -1.0),
            b: DVec2::new(0.0, 1.0),
            radius: 0.5,
        };
        let side = collide(&pill, &circle(1.0, 0.5, 1.0)).unwrap();
        assert!(
            close(side.normal, DVec2::X) && (side.depth() - 0.5).abs() < 1e-9,
            "{side:?}"
        );
        let floor = square(0.0, -11.4, 10.0);
        let rest = collide(&floor, &pill).unwrap();
        assert!(
            close(rest.normal, DVec2::Y) && (rest.depth() - 0.1).abs() < 1e-6,
            "{rest:?}"
        );
        let lying = WorldShape::Capsule {
            a: DVec2::new(-1.0, -1.0),
            b: DVec2::new(1.0, -1.0),
            radius: 0.5,
        };
        let flat = collide(&square(0.0, -11.4, 10.0), &lying).unwrap();
        assert_eq!(flat.count, 2, "누운 캡슐은 두 점으로 선다: {flat:?}");
        let other = WorldShape::Capsule {
            a: DVec2::new(0.8, -1.0),
            b: DVec2::new(0.8, 1.0),
            radius: 0.5,
        };
        let pair = collide(&pill, &other).unwrap();
        assert!(
            close(pair.normal, DVec2::X) && (pair.depth() - 0.2).abs() < 1e-6,
            "{pair:?}"
        );
        let hit = raycast(&pill, DVec2::new(-5.0, 0.0), DVec2::X, 100.0).unwrap();
        assert!((hit.distance - 4.5).abs() < 1e-9, "{hit:?}");
    }
}
