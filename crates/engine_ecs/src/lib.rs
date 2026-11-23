//! ECS 월드.
//!
//! M0 범위: **리소스**(월드에 하나만 존재하는 전역 데이터)만 지원한다.
//! 엔티티·컴포넌트·쿼리는 M1에서 추가한다.
//!
//! UE 대응: `UWorld`가 소유하는 서브시스템(`UWorldSubsystem`) 저장소. 차이점은 "모든 데이터를
//! `World` 한 곳이 소유하고, 다른 코드는 빌려 쓴다"는 것 (설계 원칙 P1).

use std::any::{Any, TypeId};
use std::collections::HashMap;

/// 리소스로 저장할 수 있는 타입. M1에서 `#[derive(Resource)]`로 바뀔 예정이며,
/// 지금은 `Send + Sync + 'static`인 모든 타입이 리소스가 될 수 있다.
pub trait Resource: Any + Send + Sync {}

impl<T: Any + Send + Sync> Resource for T {}

/// 게임 상태 전체를 소유하는 컨테이너.
#[derive(Default)]
pub struct World {
    resources: HashMap<TypeId, Box<dyn Any + Send + Sync>>,
}

impl World {
    /// 빈 월드를 만든다.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// 리소스를 넣는다. 같은 타입이 이미 있으면 교체하고 이전 값을 돌려준다.
    pub fn insert_resource<R: Resource>(&mut self, value: R) -> Option<R> {
        self.resources
            .insert(TypeId::of::<R>(), Box::new(value))
            .and_then(|old| old.downcast::<R>().ok())
            .map(|boxed| *boxed)
    }

    /// 리소스를 읽기 전용으로 빌린다. 없으면 `None`.
    #[must_use]
    pub fn resource<R: Resource>(&self) -> Option<&R> {
        self.resources
            .get(&TypeId::of::<R>())
            .and_then(|r| r.downcast_ref::<R>())
    }

    /// 리소스를 수정 가능하게 빌린다. 없으면 `None`.
    #[must_use]
    pub fn resource_mut<R: Resource>(&mut self) -> Option<&mut R> {
        self.resources
            .get_mut(&TypeId::of::<R>())
            .and_then(|r| r.downcast_mut::<R>())
    }

    /// 리소스가 있는지 확인한다.
    #[must_use]
    pub fn contains_resource<R: Resource>(&self) -> bool {
        self.resources.contains_key(&TypeId::of::<R>())
    }

    /// 리소스를 꺼내 소유권을 돌려받는다.
    pub fn remove_resource<R: Resource>(&mut self) -> Option<R> {
        self.resources
            .remove(&TypeId::of::<R>())
            .and_then(|r| r.downcast::<R>().ok())
            .map(|boxed| *boxed)
    }
}

#[cfg(test)]
mod tests {
    use super::World;

    #[derive(Debug, PartialEq)]
    struct Score(u32);

    #[test]
    fn insert_get_replace_remove() {
        let mut world = World::new();
        assert!(world.resource::<Score>().is_none());

        assert_eq!(world.insert_resource(Score(1)), None);
        assert_eq!(world.resource::<Score>(), Some(&Score(1)));

        world.resource_mut::<Score>().unwrap().0 += 10;
        assert_eq!(world.resource::<Score>(), Some(&Score(11)));

        assert_eq!(world.insert_resource(Score(5)), Some(Score(11)));
        assert_eq!(world.remove_resource::<Score>(), Some(Score(5)));
        assert!(!world.contains_resource::<Score>());
    }
}
