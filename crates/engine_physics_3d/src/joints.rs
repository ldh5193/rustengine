//! 3D 관절: 고정·경첩·구·밧줄. 이 엔티티(A)와 `other`(B, 비면 월드 점)를 잇는다.

use engine_ecs::Component;
use engine_reflect::Reflect;
use glam::Vec3;

/// 관절 종류.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub enum Joint3dKind {
    /// 붙여 놓는다 (상대 위치·회전 고정)
    Fixed,
    /// 경첩: `axis`(A 로컬)로만 돈다. `limits`가 있으면 그 각도(도) 안에서만
    Hinge {
        /// 회전축
        axis: Vec3,
        /// 각도 범위 (최소, 최대, 도). 같으면 제한 없음
        limits: [f32; 2],
    },
    /// 구 관절: 한 점에 묶이고 어느 방향으로나 돈다
    #[default]
    Ball,
    /// 밧줄: 두 점이 이 거리보다 멀어지지 않는다
    Rope {
        /// 최대 거리 (m)
        length: f32,
    },
}

/// 이 엔티티(동적 강체)를 `other`에 잇는 관절. `other`가 비면 `anchor_b`는 월드 좌표.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
#[reflect(default)]
pub struct Joint3d {
    /// 이어질 엔티티 (이름·씬 키, 비면 월드)
    pub other: String,
    /// 종류
    pub kind: Joint3dKind,
    /// A의 고정점 (A 로컬)
    pub anchor_a: Vec3,
    /// B의 고정점 (B 로컬, `other`가 비면 월드)
    pub anchor_b: Vec3,
}

impl Joint3d {
    /// `other`와 고정점 둘로 만든다.
    #[must_use]
    pub fn new(other: &str, kind: Joint3dKind, anchor_a: Vec3, anchor_b: Vec3) -> Self {
        Self {
            other: other.to_owned(),
            kind,
            anchor_a,
            anchor_b,
        }
    }
}
