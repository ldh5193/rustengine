//! 충돌 이벤트: 이번 틱에 닿기 시작한·닿아 있는·떨어진 쌍.

use engine_ecs::Entity;
use glam::DVec2;

/// 두 콜라이더가 닿아 있는 상태 하나. `a`의 엔티티 번호가 `b`보다 작다.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Collision {
    /// 엔티티 (번호가 작은 쪽)
    pub a: Entity,
    /// 엔티티 (번호가 큰 쪽)
    pub b: Entity,
    /// 단위 법선, a → b
    pub normal: DVec2,
    /// 파고든 깊이
    pub depth: f64,
    /// 대표 접촉점
    pub point: DVec2,
    /// 둘 중 하나라도 센서인지
    pub sensor: bool,
}

impl Collision {
    /// `entity`의 상대. `entity`가 이 쌍에 없으면 `None`.
    #[must_use]
    pub fn other(&self, entity: Entity) -> Option<Entity> {
        if self.a == entity {
            Some(self.b)
        } else if self.b == entity {
            Some(self.a)
        } else {
            None
        }
    }

    pub(crate) fn key(&self) -> (u64, u64) {
        (self.a.to_bits(), self.b.to_bits())
    }
}

/// 이번 프레임의 충돌 이벤트 (프레임 시작에 비운다).
#[derive(Debug, Default)]
pub struct CollisionEvents {
    /// 닿기 시작한 쌍
    pub started: Vec<Collision>,
    /// 떨어진 쌍 (한쪽이 지워져도 온다)
    pub ended: Vec<(Entity, Entity)>,
}

impl CollisionEvents {
    /// `entity`가 닿기 시작한 상대들.
    pub fn started_with(&self, entity: Entity) -> impl Iterator<Item = (Entity, &Collision)> + '_ {
        self.started
            .iter()
            .filter_map(move |c| c.other(entity).map(|o| (o, c)))
    }
}
