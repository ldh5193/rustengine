//! 디버그 그리기 (UE `DrawDebugLine`·`DrawDebugBox`·`DrawDebugCircle`).
//!
//! ```ignore
//! fn show_aim(mut draw: ResMut<DebugDraw>, q: Query<&GlobalTransform, With<Player>>) {
//!     for t in &q { draw.circle(t.translation.truncate(), 40.0, Color::YELLOW); }   // 이번 프레임만
//! }
//! ```
//! 같은 도형을 AI가 `debug.draw` 명령으로 그릴 수 있다 (`duration_secs`로 몇 초 유지).

use glam::DVec2;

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

    /// 선분 목록으로 펼친다: `out(from, to, color)`.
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
