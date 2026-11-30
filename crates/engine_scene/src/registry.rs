//! 타입 레지스트리: 씬 파일의 컴포넌트 이름(`"Health"`) → 읽기·쓰기 함수.
//!
//! UE 대응: `UClass` 레지스트리(`FindObject<UClass>`). 차이점: 등록은 명시적이다
//! (`app.register_component::<Health>()`). 등록하지 않은 컴포넌트는 씬에 저장되지 않는다.

use std::collections::BTreeMap;

use engine_ecs::{Component, Entity, Name, World};
use engine_reflect::{Reflect, ReflectError, TypeInfo, Value};

type GetFn = fn(&World, Entity) -> Option<Value>;
type HasFn = fn(&World, Entity) -> bool;
type InsertFn = fn(&mut World, Entity, &Value) -> Result<(), ReflectError>;
type RemoveFn = fn(&mut World, Entity) -> bool;
type CanonFn = fn(&Value) -> Result<Value, ReflectError>;

/// 등록된 컴포넌트 하나.
pub struct ComponentRegistration {
    info: TypeInfo,
    info_fn: fn() -> TypeInfo,
    default: Value,
    get: GetFn,
    has: HasFn,
    insert: InsertFn,
    remove: RemoveFn,
    canon: CanonFn,
}

impl ComponentRegistration {
    /// 씬 파일에서 쓰는 이름 (타입의 짧은 이름).
    #[must_use]
    pub fn name(&self) -> &'static str {
        self.info.name
    }

    /// 타입 정보.
    #[must_use]
    pub fn info(&self) -> &TypeInfo {
        &self.info
    }

    /// 타입 정보를 만드는 함수 (`T::type_info`). 핫패치 뒤 "지금 코드의" 타입 모양을 다시 얻을 때 쓴다.
    #[must_use]
    pub fn info_fn(&self) -> fn() -> TypeInfo {
        self.info_fn
    }

    /// `Default::default()`의 값 트리. 저장 시 기본값 생략, 로드 시 빠진 필드 채우기에 쓴다.
    #[must_use]
    pub fn default_value(&self) -> &Value {
        &self.default
    }

    /// 엔티티의 이 컴포넌트를 값 트리로.
    #[must_use]
    pub fn value_of(&self, world: &World, entity: Entity) -> Option<Value> {
        (self.get)(world, entity)
    }

    /// 엔티티가 이 컴포넌트를 가졌는지.
    #[must_use]
    pub fn present(&self, world: &World, entity: Entity) -> bool {
        (self.has)(world, entity)
    }

    /// 값 트리로 컴포넌트를 만들어 넣는다 (모든 필드가 채워진 값이어야 함).
    ///
    /// # Errors
    /// 값이 타입과 맞지 않으면 [`ReflectError`].
    pub fn insert(
        &self,
        world: &mut World,
        entity: Entity,
        value: &Value,
    ) -> Result<(), ReflectError> {
        (self.insert)(world, entity, value)
    }

    /// 값을 타입에 한 번 통과시킨 모양 (`T::from_value → to_value`). 파일 값(`F64`, `Some` 생략형)과
    /// 실행 중 값(`F32`, `Some(..)`)을 같은 모양으로 맞춰 비교할 때 쓴다 (프리팹 덮어쓰기 계산).
    ///
    /// # Errors
    /// 값이 타입과 맞지 않으면 [`ReflectError`] (모든 필드가 채워진 값이어야 함).
    pub fn canonical(&self, value: &Value) -> Result<Value, ReflectError> {
        (self.canon)(value)
    }

    /// 엔티티에서 이 컴포넌트를 뗀다. 없었으면 `false`.
    pub fn remove(&self, world: &mut World, entity: Entity) -> bool {
        (self.remove)(world, entity)
    }
}

/// 씬에 저장·로드할 수 있는 컴포넌트 목록. 이름순으로 보관한다 (출력 순서 고정, 설계 §4.7.5).
pub struct TypeRegistry {
    components: BTreeMap<&'static str, ComponentRegistration>,
}

impl Default for TypeRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl TypeRegistry {
    /// 엔진 기본 컴포넌트(`Name`)가 등록된 레지스트리.
    #[must_use]
    pub fn new() -> Self {
        let mut registry = Self {
            components: BTreeMap::new(),
        };
        registry.register::<Name>();
        registry
    }

    /// 컴포넌트를 등록한다. 같은 짧은 이름의 다른 타입이 이미 있으면 에러 로그 후 무시.
    pub fn register<T: Component + Reflect + Default>(&mut self) -> &mut Self {
        let info = T::type_info();
        if let Some(existing) = self.components.get(info.name) {
            engine_diag::engine_ensure!(
                existing.info.type_path == info.type_path,
                "컴포넌트 이름 `{}` 충돌: {}와 {} (씬 파일은 짧은 이름으로 구분하므로 이름을 바꿔야 합니다)",
                info.name,
                existing.info.type_path,
                info.type_path
            );
            return self;
        }
        self.components.insert(
            info.name,
            ComponentRegistration {
                default: T::default().to_value(),
                info,
                info_fn: T::type_info,
                get: |world, entity| world.get::<T>(entity).map(Reflect::to_value),
                has: |world, entity| world.has::<T>(entity),
                insert: |world, entity, value| {
                    let component = T::from_value(value)?;
                    world.insert(entity, component);
                    Ok(())
                },
                remove: |world, entity| world.remove::<T>(entity).is_some(),
                canon: |value| T::from_value(value).map(|t| t.to_value()),
            },
        );
        self
    }

    /// 이름으로 찾는다.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&ComponentRegistration> {
        self.components.get(name)
    }

    /// 이름순으로 순회한다.
    pub fn iter(&self) -> impl Iterator<Item = &ComponentRegistration> {
        self.components.values()
    }

    /// 등록된 컴포넌트 수.
    #[must_use]
    pub fn len(&self) -> usize {
        self.components.len()
    }

    /// 비어 있는지.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.components.is_empty()
    }
}
