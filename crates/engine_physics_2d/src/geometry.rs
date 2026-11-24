//! 2D 도형 계산: 월드 도형, 경계 상자, 겹침 판정(접촉점·법선·깊이), 광선 판정.
//!
//! 모든 계산은 f64 사칙연산과 `sqrt`만 쓴다 (`sin`/`cos` 없음) — 플랫폼마다 결과가 같도록 (설계 §4.13, 계획 A3).
//! 회전은 각도가 아니라 x축 방향 벡터 `(cos, sin)`으로 들고 다닌다.
//!
//! 참고: Christer Ericson, *Real-Time Collision Detection* 4·5장 (경계 볼륨, SAT),
//! Erin Catto, `Box2D` Lite (상자-상자 접촉점 자르기).

use glam::DVec2;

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
    /// 회전한 상자 (OBB)
    Box {
        /// 중심
        center: DVec2,
        /// 상자의 x축 방향 (단위 벡터, `(cos, sin)`)
        axis: DVec2,
        /// 반 크기
        half: DVec2,
    },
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

/// `axis`(x축)에 수직인 y축.
fn perp(v: DVec2) -> DVec2 {
    DVec2::new(-v.y, v.x)
}

impl WorldShape {
    /// 중심.
    #[must_use]
    pub fn center(&self) -> DVec2 {
        match *self {
            Self::Circle { center, .. } | Self::Box { center, .. } => center,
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
        }
    }

    /// 꼭짓점 4개 (상자만, 반시계). 디버그 그리기용.
    #[must_use]
    pub fn corners(&self) -> Option<[DVec2; 4]> {
        match *self {
            Self::Circle { .. } => None,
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

/// 두 도형의 접촉 정보. 법선은 **a → b** 방향 (b를 이 방향으로 밀면 떨어진다).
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
    }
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

/// 상자(a) → 원(b) 방향 접촉.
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

/// 상자의 한 축으로 본 겹침 (반지름의 합 - 중심 거리).
fn overlap_on(n: DVec2, d: DVec2, a: (DVec2, DVec2), b: (DVec2, DVec2)) -> f64 {
    let radius = |(axis, half): (DVec2, DVec2)| {
        (axis.dot(n) * half.x).abs() + (perp(axis).dot(n) * half.y).abs()
    };
    radius(a) + radius(b) - d.dot(n).abs()
}

/// 상자-상자: 분리축(SAT)으로 가장 얕은 축을 찾고, 그 면에 다른 상자의 면을 잘라 접촉점 1~2개를 만든다.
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
    // 후보 축: (축, 기준 상자가 a인지, 기준 상자 안에서 그 축의 반 길이, 수직 반 길이)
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
        // a의 면을 조금 더 선호한다 (축이 거의 같을 때 기준 면이 프레임마다 바뀌어 떨리는 것을 막음, Box2D와 같음)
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
    // 기준 면 법선: 기준 상자 → 상대 상자
    let n = if (inc_center - ref_center).dot(axis) >= 0.0 {
        axis
    } else {
        -axis
    };
    let t = perp(n);

    // 상대 상자에서 n과 가장 반대를 보는 면 (선분 두 끝점)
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

    // 기준 면의 옆면 두 개로 자른다
    let side = t.dot(ref_center);
    if !clip(&mut segment, -t, -side + half_t) || !clip(&mut segment, t, side + half_t) {
        return None;
    }

    // 기준 면 아래에 있는 점만 접촉점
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
                // 두 표면의 가운데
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

/// 선분을 반평면 `dot(normal, p) <= offset`으로 자른다. 다 잘려 나가면 `false`.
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
        // 중심이 상자 안
        let inside = collide(&square(0.0, 0.0, 2.0), &circle(1.5, 0.0, 1.0)).unwrap();
        assert!(close(inside.normal, DVec2::X));
        assert!((inside.depth() - 1.5).abs() < 1e-12);
    }

    #[test]
    fn boxes_resting_give_two_points() {
        // 큰 바닥 위에 살짝 파묻힌 상자: 법선 위, 접촉점 2개, 깊이 0.1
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
        // 반대 순서면 법선이 반대
        let back = collide(&crate_, &floor).unwrap();
        assert!(close(back.normal, -DVec2::Y));
        assert!(collide(&floor, &square(0.0, 1.5, 0.4)).is_none());
    }

    #[test]
    fn rotated_box_corner_contact() {
        // 45도 돌린 상자의 꼭짓점이 바닥을 찌른다 → 접촉점 1개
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
}
