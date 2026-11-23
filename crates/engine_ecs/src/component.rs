//! 컴포넌트 트레이트와 컴포넌트 타입 목록.
//!
//! UE 대응: `UActorComponent`. 차이점: 여기의 컴포넌트는 **순수 데이터**(로직 없음)이고,
//! 엔티티 하나에 같은 타입은 하나만 붙는다 (설계 원칙 P2).

use std::any::{TypeId, type_name};
use std::collections::HashMap;

use crate::archetype::{Column, TypedColumn};

/// 엔티티에 붙는 데이터. `#[derive(Component)]`로 구현한다.
pub trait Component: Send + Sync + 'static {}

/// 월드 안에서 컴포넌트 타입을 가리키는 작은 번호. 아키타입 키로 쓴다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ComponentId(u32);

impl ComponentId {
    /// 0부터 시작하는 번호.
    #[must_use]
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// 등록된 컴포넌트 타입 정보.
pub struct ComponentInfo {
    name: &'static str,
    type_id: TypeId,
    new_column: fn() -> Box<dyn Column>,
}

impl ComponentInfo {
    /// Rust 타입 경로 (예: `my_game::Health`).
    #[must_use]
    pub fn name(&self) -> &'static str {
        self.name
    }

    /// Rust `TypeId`.
    #[must_use]
    pub fn type_id(&self) -> TypeId {
        self.type_id
    }

    pub(crate) fn new_column(&self) -> Box<dyn Column> {
        (self.new_column)()
    }
}

/// 월드에 등록된 컴포넌트 타입 목록. 처음 쓰일 때 자동 등록된다.
#[derive(Default)]
pub struct Components {
    infos: Vec<ComponentInfo>,
    by_type: HashMap<TypeId, ComponentId>,
}

impl Components {
    /// 타입을 등록하고 번호를 돌려준다. 이미 등록돼 있으면 기존 번호.
    pub fn register<T: Component>(&mut self) -> ComponentId {
        let type_id = TypeId::of::<T>();
        if let Some(&id) = self.by_type.get(&type_id) {
            return id;
        }
        let Ok(raw) = u32::try_from(self.infos.len()) else {
            engine_diag::engine_check_no_entry!("컴포넌트 타입 수가 u32 범위를 넘었습니다");
        };
        let id = ComponentId(raw);
        self.infos.push(ComponentInfo {
            name: type_name::<T>(),
            type_id,
            new_column: || Box::new(TypedColumn::<T>::default()),
        });
        self.by_type.insert(type_id, id);
        id
    }

    /// 등록된 타입의 번호. 등록 전이면 `None`.
    #[must_use]
    pub fn id<T: Component>(&self) -> Option<ComponentId> {
        self.by_type.get(&TypeId::of::<T>()).copied()
    }

    /// 번호로 타입 정보를 찾는다.
    #[must_use]
    pub fn info(&self, id: ComponentId) -> Option<&ComponentInfo> {
        self.infos.get(id.index())
    }

    /// 등록된 타입 수.
    #[must_use]
    pub fn len(&self) -> usize {
        self.infos.len()
    }

    /// 등록된 타입이 없는지.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.infos.is_empty()
    }
}
