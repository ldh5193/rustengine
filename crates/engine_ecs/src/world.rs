//! 월드: 엔티티·컴포넌트·리소스를 모두 소유하는 컨테이너 (설계 원칙 P1).
//!
//! UE 대응: `UWorld`. 차이점: UE는 액터 객체가 각자 데이터를 들고 있고 월드는 목록만 가진다.
//! 여기서는 **월드가 모든 데이터를 직접 소유**하고, 바깥 코드는 `Entity` 번호로 가리키며 필요할 때 빌린다.

use std::any::{Any, TypeId};
use std::collections::HashMap;

use crate::archetype::{Archetype, ArchetypeId};
use crate::bundle::Bundle;
use crate::component::{Component, ComponentId, Components};
use crate::entity::{Entities, Entity, EntityLocation};
use crate::hierarchy::{ChildOf, Children};
use crate::query::{QueryData, QueryFilter, QueryIter};
use crate::type_map::TypeIdMap;

/// 리소스로 저장할 수 있는 타입: 월드에 하나만 존재하는 전역 데이터 (`Time`, 설정 등).
pub trait Resource: Any + Send + Sync {}

/// 타입이 지워진 리소스 상자.
pub(crate) type ResourceBox = Box<dyn Any + Send + Sync>;

impl<T: Any + Send + Sync> Resource for T {}

/// 게임 상태 전체를 소유하는 컨테이너.
pub struct World {
    resources: TypeIdMap<ResourceBox>,
    entities: Entities,
    components: Components,
    archetypes: Vec<Archetype>,
    archetype_by_components: HashMap<Vec<ComponentId>, ArchetypeId>,
}

impl Default for World {
    fn default() -> Self {
        Self::new()
    }
}

impl World {
    /// 빈 월드. 컴포넌트 없는 엔티티용 빈 아키타입 하나로 시작한다.
    #[must_use]
    pub fn new() -> Self {
        let components = Components::default();
        let empty = Archetype::new(ArchetypeId::EMPTY, Vec::new(), &components);
        let mut archetype_by_components = HashMap::new();
        archetype_by_components.insert(Vec::new(), ArchetypeId::EMPTY);
        Self {
            resources: TypeIdMap::default(),
            entities: Entities::default(),
            components,
            archetypes: vec![empty],
            archetype_by_components,
        }
    }

    // ------------------------------------------------------------------ 엔티티

    /// 컴포넌트 묶음을 가진 엔티티를 만든다.
    pub fn spawn<B: Bundle>(&mut self, bundle: B) -> Entity {
        let mut ids = Vec::new();
        B::register(&mut self.components, &mut ids);
        ids.sort_unstable();
        let before = ids.len();
        ids.dedup();
        engine_diag::engine_check!(
            ids.len() == before,
            "번들에 같은 컴포넌트 타입이 두 번 들어 있습니다"
        );

        let hierarchy = [
            self.components.id::<ChildOf>(),
            self.components.id::<Children>(),
        ]
        .into_iter()
        .flatten()
        .any(|id| ids.binary_search(&id).is_ok());
        let archetype_id = self.archetype_for(ids);
        let entity = self.entities.alloc();
        let archetype = &mut self.archetypes[archetype_id.index()];
        bundle.write(archetype, &self.components);
        let row = archetype.push_entity(entity);
        archetype.debug_check_consistent();
        self.entities.set_location(
            entity,
            EntityLocation {
                archetype: archetype_id,
                row,
            },
        );
        if hierarchy {
            self.fix_spawned_hierarchy(entity);
        }
        entity
    }

    /// 컴포넌트 없는 엔티티를 만든다.
    pub fn spawn_empty(&mut self) -> Entity {
        let entity = self.entities.alloc();
        let row = self.archetypes[ArchetypeId::EMPTY.index()].push_entity(entity);
        self.entities.set_location(
            entity,
            EntityLocation {
                archetype: ArchetypeId::EMPTY,
                row,
            },
        );
        entity
    }

    /// 엔티티 하나만 삭제한다. 이미 없으면 `false`.
    /// 부모의 자식 목록에서 빠지고, 자식들은 루트가 된다. 자손까지 지우려면 [`World::despawn_recursive`].
    pub fn despawn(&mut self, entity: Entity) -> bool {
        if !self.contains(entity) {
            return false;
        }
        self.detach_before_despawn(entity);
        let Some(location) = self.entities.location(entity) else {
            return false;
        };
        let archetype = &mut self.archetypes[location.archetype.index()];
        let moved = archetype.swap_remove_drop(location.row);
        archetype.debug_check_consistent();
        if let Some(moved) = moved {
            self.entities.set_location(moved, location);
        }
        self.entities.free(entity)
    }

    /// 엔티티가 살아 있는지.
    #[must_use]
    pub fn contains(&self, entity: Entity) -> bool {
        self.entities.location(entity).is_some()
    }

    /// 살아 있는 엔티티 수.
    #[must_use]
    pub fn entity_count(&self) -> usize {
        self.entities.alive()
    }

    /// 살아 있는 모든 엔티티 (아키타입 순서).
    pub fn iter_entities(&self) -> impl Iterator<Item = Entity> + '_ {
        self.archetypes
            .iter()
            .flat_map(|a| a.entities().iter().copied())
    }

    // ------------------------------------------------------------------ 컴포넌트

    /// 컴포넌트를 넣는다. 이미 있으면 값을 교체한다. 엔티티가 없으면 `false`.
    ///
    /// 계층 컴포넌트는 불변식을 지키도록 돌린다: `ChildOf`는 [`World::set_parent`]와 같고
    /// (실패하면 `false`), `Children`은 파생 데이터라 넣지 않는다 (`false`).
    pub fn insert<T: Component>(&mut self, entity: Entity, component: T) -> bool {
        let any: &dyn Any = &component;
        if let Some(child_of) = any.downcast_ref::<ChildOf>() {
            return self.insert_child_of(entity, child_of);
        }
        if any.is::<Children>() {
            tracing::warn!(%entity, "Children은 직접 넣을 수 없습니다 (set_parent를 쓸 것)");
            return false;
        }
        self.insert_raw(entity, component)
    }

    /// 계층 처리 없이 컴포넌트를 넣는다.
    pub(crate) fn insert_raw<T: Component>(&mut self, entity: Entity, component: T) -> bool {
        let id = self.components.register::<T>();
        let Some(location) = self.entities.location(entity) else {
            return false;
        };
        let source = &mut self.archetypes[location.archetype.index()];
        if source.contains(id) {
            if let Some(slot) = source
                .column_mut::<T>(id)
                .and_then(|c| c.get_mut(location.row))
            {
                *slot = component;
            }
            return true;
        }
        let mut ids = source.components().to_vec();
        ids.push(id);
        ids.sort_unstable();
        let target = self.archetype_for(ids);
        let (new_row, moved) = self.move_entity(location, target, None);
        if let Some(column) = self.archetypes[target.index()].column_mut::<T>(id) {
            column.push(component);
        }
        self.finish_move(entity, location, target, new_row, moved);
        true
    }

    /// 컴포넌트를 빼서 돌려준다. 없으면 `None`.
    ///
    /// 계층 컴포넌트는 불변식을 지키도록 돌린다: `ChildOf`를 빼면 [`World::remove_parent`]와 같고,
    /// `Children`을 빼면 자식들이 모두 루트가 된다.
    pub fn remove<T: Component>(&mut self, entity: Entity) -> Option<T> {
        let type_id = TypeId::of::<T>();
        if type_id == TypeId::of::<ChildOf>() {
            let value: Box<dyn Any> = Box::new(self.take_parent(entity)?);
            return value.downcast::<T>().ok().map(|b| *b);
        }
        if type_id == TypeId::of::<Children>() {
            let value: Box<dyn Any> = Box::new(self.take_children(entity)?);
            return value.downcast::<T>().ok().map(|b| *b);
        }
        self.remove_raw::<T>(entity)
    }

    /// 계층 처리 없이 컴포넌트를 뺀다.
    pub(crate) fn remove_raw<T: Component>(&mut self, entity: Entity) -> Option<T> {
        let id = self.components.id::<T>()?;
        let location = self.entities.location(entity)?;
        let source = &mut self.archetypes[location.archetype.index()];
        if !source.contains(id) {
            return None;
        }
        let value = source.column_mut::<T>(id)?.swap_remove(location.row);
        let ids: Vec<ComponentId> = source
            .components()
            .iter()
            .copied()
            .filter(|&c| c != id)
            .collect();
        let target = self.archetype_for(ids);
        let (new_row, moved) = self.move_entity(location, target, Some(id));
        self.finish_move(entity, location, target, new_row, moved);
        Some(value)
    }

    /// 컴포넌트를 읽는다.
    #[must_use]
    pub fn get<T: Component>(&self, entity: Entity) -> Option<&T> {
        let id = self.components.id::<T>()?;
        let location = self.entities.location(entity)?;
        self.archetypes[location.archetype.index()]
            .column::<T>(id)?
            .get(location.row)
    }

    /// 컴포넌트를 수정 가능하게 빌린다.
    #[must_use]
    pub fn get_mut<T: Component>(&mut self, entity: Entity) -> Option<&mut T> {
        let id = self.components.id::<T>()?;
        let location = self.entities.location(entity)?;
        self.archetypes[location.archetype.index()]
            .column_mut::<T>(id)?
            .get_mut(location.row)
    }

    /// 컴포넌트를 가졌는지.
    #[must_use]
    pub fn has<T: Component>(&self, entity: Entity) -> bool {
        self.get::<T>(entity).is_some()
    }

    /// 쿼리: 조건에 맞는 모든 엔티티를 순회한다. `&mut T`가 있으면 그 컴포넌트를 수정할 수 있다.
    pub fn query<Q: QueryData>(&mut self) -> QueryIter<'_, Q, ()> {
        QueryIter::new(&mut self.archetypes, &self.components)
    }

    /// 필터가 있는 쿼리. 예: `world.query_filtered::<&mut Position, Without<Frozen>>()`.
    pub fn query_filtered<Q: QueryData, F: QueryFilter>(&mut self) -> QueryIter<'_, Q, F> {
        QueryIter::new(&mut self.archetypes, &self.components)
    }

    /// 등록된 컴포넌트 타입 목록.
    #[must_use]
    pub fn components(&self) -> &Components {
        &self.components
    }

    /// 아키타입 목록 (진단용).
    #[must_use]
    pub fn archetypes(&self) -> &[Archetype] {
        &self.archetypes
    }

    fn archetype_for(&mut self, ids: Vec<ComponentId>) -> ArchetypeId {
        if let Some(&id) = self.archetype_by_components.get(&ids) {
            return id;
        }
        let Ok(raw) = u32::try_from(self.archetypes.len()) else {
            engine_diag::engine_check_no_entry!("아키타입 수가 u32 범위를 넘었습니다");
        };
        let id = ArchetypeId(raw);
        self.archetypes
            .push(Archetype::new(id, ids.clone(), &self.components));
        self.archetype_by_components.insert(ids, id);
        id
    }

    fn move_entity(
        &mut self,
        from: EntityLocation,
        to: ArchetypeId,
        skip: Option<ComponentId>,
    ) -> (usize, Option<Entity>) {
        let Ok([source, target]) = self
            .archetypes
            .get_disjoint_mut([from.archetype.index(), to.index()])
        else {
            engine_diag::engine_check_no_entry!("같은 아키타입 사이의 이동은 없어야 합니다");
        };
        source.move_row_to(from.row, target, skip)
    }

    fn finish_move(
        &mut self,
        entity: Entity,
        from: EntityLocation,
        to: ArchetypeId,
        new_row: usize,
        moved: Option<Entity>,
    ) {
        self.archetypes[from.archetype.index()].debug_check_consistent();
        self.archetypes[to.index()].debug_check_consistent();
        self.entities.set_location(
            entity,
            EntityLocation {
                archetype: to,
                row: new_row,
            },
        );
        if let Some(moved) = moved {
            self.entities.set_location(moved, from);
        }
    }

    // ------------------------------------------------------------------ 리소스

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

    /// 시스템 실행용으로 월드를 쪼갠다: 아키타입마다 열 대여 상태 + 엔티티 위치 + 컴포넌트 목록.
    /// 버퍼는 호출자가 넘겨 재사용한다 (매 실행 할당하지 않도록).
    pub(crate) fn split<'w>(
        &'w mut self,
        mut views: Vec<crate::archetype::ArchetypeView<'w>>,
        mut slots: Vec<crate::archetype::Slot<'w>>,
    ) -> crate::system::SystemCtx<'w> {
        views.clear();
        slots.clear();
        for archetype in &mut self.archetypes {
            let first = slots.len();
            views.push(archetype.lend(first, &mut slots));
        }
        crate::system::SystemCtx {
            views,
            slots,
            resources: Vec::new(),
            entities: &self.entities,
            components: &self.components,
        }
    }

    pub(crate) fn components_mut(&mut self) -> &mut Components {
        &mut self.components
    }

    /// 시스템 실행 동안 리소스를 상자째 꺼낸다 (배치가 소유하고 시스템들에 빌려준다).
    pub(crate) fn take_resource_raw(&mut self, id: TypeId) -> Option<ResourceBox> {
        self.resources.remove(&id)
    }

    /// 꺼낸 상자를 되돌린다.
    pub(crate) fn put_resource_raw(&mut self, id: TypeId, value: ResourceBox) {
        self.resources.insert(id, value);
    }

    /// 타입 번호로 리소스가 있는지.
    pub(crate) fn has_resource_id(&self, id: TypeId) -> bool {
        self.resources.contains_key(&id)
    }

    /// 리소스를 꺼내 소유권을 돌려받는다.
    pub fn remove_resource<R: Resource>(&mut self) -> Option<R> {
        self.resources
            .remove(&TypeId::of::<R>())
            .and_then(|r| r.downcast::<R>().ok())
            .map(|boxed| *boxed)
    }
}
