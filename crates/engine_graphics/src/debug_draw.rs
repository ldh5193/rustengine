//! 디버그 그리기 (UE `DrawDebugLine`·`DrawDebugBox`·`DrawDebugCircle`).
//!
//! ```ignore
//! fn show_aim(mut draw: ResMut<DebugDraw>, q: Query<&GlobalTransform, With<Player>>) {
//!     for t in &q { draw.circle(t.translation.truncate(), 40.0, Color::YELLOW); }   // 이번 프레임만
//! }
//! ```
//! 같은 도형을 AI가 `debug.draw` 명령으로 그릴 수 있다 (`duration_secs`로 몇 초 유지).
//!
//! 3D 선(`line3`·`box3`·`sphere3`)은 3D 카메라로 보며 물체에 가려진다 (M11, 3D 물리 콜라이더 표시).

use glam::{DVec2, DVec3, Quat, Vec3};

use crate::Color;

/// 도형 하나. 위치는 월드 좌표(f64).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DebugShape {
    /// 선분.
    Line {
        /// 시작
        from: DVec2,
        /// 끝
        to: DVec2,
    },
    /// 축 정렬 사각형 (테두리).
    Rect {
        /// 가운데
        center: DVec2,
        /// 전체 크기
        size: DVec2,
    },
    /// 원 (테두리, 선분 32개).
    Circle {
        /// 가운데
        center: DVec2,
        /// 반지름
        radius: f64,
    },
    /// 3D 선분 (3D 카메라로 그린다, 깊이 테스트).
    Line3 {
        /// 시작
        from: DVec3,
        /// 끝
        to: DVec3,
    },
}

#[derive(Debug, Clone, Copy)]
struct Entry {
    shape: DebugShape,
    color: Color,
    remaining_secs: f32,
}

/// 디버그 도형 목록 리소스. 수명 0이면 이번 프레임만 보인다.
#[derive(Debug, Default)]
pub struct DebugDraw {
    entries: Vec<Entry>,
}

impl DebugDraw {
    /// 도형을 `secs`초 동안 그린다 (0이면 이번 프레임만).
    pub fn shape_for(&mut self, shape: DebugShape, color: Color, secs: f32) {
        self.entries.push(Entry {
            shape,
            color,
            remaining_secs: secs.max(0.0),
        });
    }

    /// 선분 (이번 프레임만).
    pub fn line(&mut self, from: DVec2, to: DVec2, color: Color) {
        self.shape_for(DebugShape::Line { from, to }, color, 0.0);
    }

    /// 사각형 테두리 (이번 프레임만).
    pub fn rect(&mut self, center: DVec2, size: DVec2, color: Color) {
        self.shape_for(DebugShape::Rect { center, size }, color, 0.0);
    }

    /// 원 테두리 (이번 프레임만).
    pub fn circle(&mut self, center: DVec2, radius: f64, color: Color) {
        self.shape_for(DebugShape::Circle { center, radius }, color, 0.0);
    }

    /// 3D 선분 (이번 프레임만).
    pub fn line3(&mut self, from: DVec3, to: DVec3, color: Color) {
        self.shape_for(DebugShape::Line3 { from, to }, color, 0.0);
    }

    /// 3D 상자 테두리 (모서리 12개, 이번 프레임만). `half`는 반 크기.
    pub fn box3(&mut self, center: DVec3, rotation: Quat, half: Vec3, color: Color) {
        let corner = |i: u8| {
            let sign = |bit: u8| if i & bit == 0 { -1.0 } else { 1.0 };
            let local = Vec3::new(half.x * sign(1), half.y * sign(2), half.z * sign(4));
            center + (rotation * local).as_dvec3()
        };
        for (a, b) in [
            (0, 1),
            (2, 3),
            (4, 5),
            (6, 7), // x
            (0, 2),
            (1, 3),
            (4, 6),
            (5, 7), // y
            (0, 4),
            (1, 5),
            (2, 6),
            (3, 7), // z
        ] {
            self.line3(corner(a), corner(b), color);
        }
    }

    /// 3D 원 (선분 24개). `axis`에 수직인 평면 위.
    pub fn circle3(&mut self, center: DVec3, axis: Vec3, radius: f32, color: Color) {
        const SEGMENTS: u8 = 24;
        let axis = axis.normalize_or(Vec3::Y);
        let u = axis.any_orthonormal_vector();
        let v = axis.cross(u);
        let point = |i: u8| {
            let a = std::f32::consts::TAU * f32::from(i) / f32::from(SEGMENTS);
            center + ((u * a.cos() + v * a.sin()) * radius).as_dvec3()
        };
        for i in 0..SEGMENTS {
            self.line3(point(i), point(i + 1), color);
        }
    }

    /// 3D 구 (서로 수직인 원 3개, 이번 프레임만).
    pub fn sphere3(&mut self, center: DVec3, radius: f32, color: Color) {
        for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
            self.circle3(center, axis, radius, color);
        }
    }

    /// 3D 선분 목록: `out(from, to, color)`.
    pub fn for_each_segment_3d(&self, mut out: impl FnMut(DVec3, DVec3, Color)) {
        for entry in &self.entries {
            if let DebugShape::Line3 { from, to } = entry.shape {
                out(from, to, entry.color);
            }
        }
    }

    /// 모두 지운다.
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// 도형 수.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// 비었는지.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// 2D 선분 목록으로 펼친다: `out(from, to, color)` (3D 선은 [`Self::for_each_segment_3d`]).
    pub fn for_each_segment(&self, mut out: impl FnMut(DVec2, DVec2, Color)) {
        for entry in &self.entries {
            match entry.shape {
                DebugShape::Line { from, to } => out(from, to, entry.color),
                DebugShape::Rect { center, size } => {
                    let h = size * 0.5;
                    let corners = [
                        center + DVec2::new(-h.x, -h.y),
                        center + DVec2::new(h.x, -h.y),
                        center + DVec2::new(h.x, h.y),
                        center + DVec2::new(-h.x, h.y),
                    ];
                    for i in 0..4 {
                        out(corners[i], corners[(i + 1) % 4], entry.color);
                    }
                }
                DebugShape::Circle { center, radius } => {
                    const SEGMENTS: u32 = 32;
                    let point = |i: u32| {
                        let a = std::f64::consts::TAU * f64::from(i) / f64::from(SEGMENTS);
                        center + DVec2::new(a.cos(), a.sin()) * radius
                    };
                    for i in 0..SEGMENTS {
                        out(point(i), point(i + 1), entry.color);
                    }
                }
                DebugShape::Line3 { .. } => {}
            }
        }
    }

    /// 시간을 흘려 수명이 다한 도형을 지운다 (프레임 끝).
    pub fn age(&mut self, dt: f32) {
        self.entries.retain_mut(|e| {
            e.remaining_secs -= dt;
            e.remaining_secs > 0.0
        });
    }
}
