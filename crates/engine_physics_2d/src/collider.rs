//! 콜라이더: 모양과 충돌 층·센서·한쪽 발판 설정.

use engine_ecs::Component;
use engine_reflect::Reflect;
use glam::{DVec2, DVec3, Quat, Vec3};

use crate::geometry::WorldShape;
use crate::polygon;

/// 콜라이더 모양 (엔티티 기준, `Transform`의 회전·스케일이 적용된다).
#[derive(Reflect, Debug, Clone, PartialEq)]
pub enum Shape {
    /// 원
    Circle {
        /// 반지름
        radius: f64,
    },
    /// 상자 (회전 가능)
    Box {
        /// 반 크기 (가로 반, 세로 반)
        half: DVec2,
    },
    /// 세로 캡슐 (캐릭터용): 가운데 선분 반 길이 + 반지름. 전체 높이 = 2 × (`half_height` + `radius`)
    Capsule {
        /// 선분 반 길이
        half_height: f64,
        /// 반지름
        radius: f64,
    },
    /// 볼록 다각형 (꼭짓점, 엔티티 기준, 8개까지 — 오목하면 볼록 껍질)
    Polygon {
        /// 꼭짓점
        points: Vec<DVec2>,
    },
}

impl Default for Shape {
    fn default() -> Self {
        Self::Circle { radius: 8.0 }
    }
}

/// 충돌 모양. 두 콜라이더는 `a.layers & b.mask != 0`이고 `b.layers & a.mask != 0`일 때만 서로 본다.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct Collider {
    /// 모양
    pub shape: Shape,
    /// 엔티티 위치에서의 오프셋 (로컬, 회전·스케일 적용)
    pub offset: DVec2,
    /// 이 콜라이더가 속한 레이어 (비트)
    pub layers: u32,
    /// 부딪힐 상대 레이어 (비트)
    pub mask: u32,
    /// 센서: 겹침만 알리고 밀어내지 않는다
    pub sensor: bool,
    /// 한쪽 방향 발판: 위(로컬 +y)에서 내려오는 것만 막는다
    pub one_way: bool,
}

impl Default for Collider {
    fn default() -> Self {
        Self {
            shape: Shape::default(),
            offset: DVec2::ZERO,
            layers: 1,
            mask: u32::MAX,
            sensor: false,
            one_way: false,
        }
    }
}

impl Collider {
    /// 원 콜라이더.
    #[must_use]
    pub fn circle(radius: f64) -> Self {
        Self {
            shape: Shape::Circle { radius },
            ..Self::default()
        }
    }

    /// 상자 콜라이더 (전체 너비·높이).
    #[must_use]
    pub fn rect(width: f64, height: f64) -> Self {
        Self {
            shape: Shape::Box {
                half: DVec2::new(width * 0.5, height * 0.5),
            },
            ..Self::default()
        }
    }

    /// 볼록 다각형 콜라이더 (엔티티 기준 꼭짓점, 8개까지).
    #[must_use]
    pub fn polygon(points: &[DVec2]) -> Self {
        Self {
            shape: Shape::Polygon {
                points: points.to_vec(),
            },
            ..Self::default()
        }
    }

    /// 세로 캡슐 콜라이더 (전체 너비·높이, 높이 ≥ 너비).
    #[must_use]
    pub fn capsule(width: f64, height: f64) -> Self {
        let radius = width * 0.5;
        Self {
            shape: Shape::Capsule {
                half_height: (height * 0.5 - radius).max(0.0),
                radius,
            },
            ..Self::default()
        }
    }

    /// 한쪽 방향 발판으로 만든다.
    #[must_use]
    pub fn one_way(mut self) -> Self {
        self.one_way = true;
        self
    }

    /// 레이어와 상대 레이어를 정한다.
    #[must_use]
    pub fn layers(mut self, layers: u32, mask: u32) -> Self {
        self.layers = layers;
        self.mask = mask;
        self
    }

    /// 센서로 만든다.
    #[must_use]
    pub fn sensor(mut self) -> Self {
        self.sensor = true;
        self
    }

    /// 월드 위치·회전·스케일을 적용한 도형.
    #[must_use]
    pub fn world_shape(&self, translation: DVec3, rotation: Quat, scale: Vec3) -> WorldShape {
        // 결정성을 위해 삼각함수 없이 사원수에서 바로 (cos, sin)을 얻는다.
        let q = rotation.as_dquat();
        let axis = DVec2::new(
            1.0 - 2.0 * (q.y * q.y + q.z * q.z),
            2.0 * (q.x * q.y + q.w * q.z),
        );
        let length = axis.length();
        let axis = if length > 1e-12 {
            axis / length
        } else {
            DVec2::X
        };
        let s = scale.as_dvec3().truncate();
        let local = self.offset * s;
        let center =
            translation.truncate() + axis * local.x + DVec2::new(-axis.y, axis.x) * local.y;
        match &self.shape {
            &Shape::Circle { radius } => WorldShape::Circle {
                center,
                radius: radius * s.x.abs().max(s.y.abs()),
            },
            &Shape::Box { half } => WorldShape::Box {
                center,
                axis,
                half: half * s.abs(),
            },
            Shape::Polygon { points } => {
                let y = DVec2::new(-axis.y, axis.x);
                let world: Vec<DVec2> = points
                    .iter()
                    .map(|p| {
                        let v = (*p + self.offset) * s;
                        translation.truncate() + axis * v.x + y * v.y
                    })
                    .collect();
                WorldShape::Polygon {
                    poly: polygon::Poly::hull(&world),
                }
            }
            &Shape::Capsule {
                half_height,
                radius,
            } => {
                let up = DVec2::new(-axis.y, axis.x) * half_height * s.y.abs();
                WorldShape::Capsule {
                    a: center - up,
                    b: center + up,
                    radius: radius * s.x.abs(),
                }
            }
        }
    }
}
