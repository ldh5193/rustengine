//! 쿼리: "이 컴포넌트들을 가진 모든 엔티티"를 순회한다.
//!
//! ```ignore
//! // 시스템 매개변수로 (권장)
//! fn movement(time: Res<Time>, mut q: Query<(&mut Position, &Velocity)>) {
//!     for (pos, vel) in &mut q { pos.0 += vel.0 * time.delta_secs(); }
//! }
//! // 월드에서 직접 (도구·테스트·`fn(&mut World)` 시스템)
//! for (pos, vel) in world.query::<(&mut Position, &Velocity)>() { /* ... */ }
//! ```
//!
//! UE 대응: `TActorIterator<AEnemy>` + `GetComponentByClass`를 엔티티마다 하는 대신,
//! 조건에 맞는 **아키타입(표)** 만 골라 열을 통째로 순회한다.
//!
//! 빌림 규칙: `&T`는 읽기, `&mut T`는 쓰기. 같은 컴포넌트를 쓰기와 다른 접근으로 동시에 요청하면
//! (`(&mut A, &A)`) `engine_check!` 실패 — 같은 데이터를 동시에 읽고 쓰는 것을 막는다.
//! 읽기끼리는 겹쳐도 된다.

use std::marker::PhantomData;

use crate::archetype::{ArchetypeParts, Slot, TypedColumn};
use crate::component::{Component, ComponentId, Components};
use crate::entity::Entity;
use crate::system::Access;

/// 쿼리에 필요한 컴포넌트 번호 목록 (8개까지는 힙 할당 없음).
pub type ComponentList = smallvec::SmallVec<[ComponentId; 8]>;

/// 쿼리로 가져올 수 있는 것: `&T`, `&mut T`, `Entity`, 그리고 이들의 튜플(최대 8개).
///
/// 한 아키타입에서 꺼낸 열 묶음이 [`QueryData::Slices`]이고, 그것을 순회하면 [`QueryData::Item`]이 나온다.
pub trait QueryData {
    /// 한 엔티티에 대해 돌려주는 값.
    type Item<'w>;
    /// 한 아키타입에서 빌린 열들 (`&[T]`, `&mut [T]`, ...).
    type Slices<'w>: Send;
    /// 한 아키타입 안을 순회하는 반복자.
    type Iter<'w>: Iterator<Item = Self::Item<'w>>;

    /// 필요한 컴포넌트 번호를 `out`에 넣는다. 등록조차 안 된 타입이면 `false` (결과 없음).
    fn required(components: &Components, out: &mut ComponentList) -> bool;

    /// 컴포넌트를 등록하고 읽기·쓰기 접근을 기록한다 (시스템 등록 시 충돌 검사용).
    fn access(components: &mut Components, access: &mut Access);

    /// 아키타입에서 열을 빌린다.
    fn fetch<'w>(parts: &mut ArchetypeParts<'_, 'w>, components: &Components) -> Self::Slices<'w>;

    /// 빌린 열을 더 짧은 수명으로 다시 빌린다 (같은 쿼리를 여러 번 순회하기 위해).
    fn reborrow<'a>(slices: &'a mut Self::Slices<'_>) -> Self::Slices<'a>;

    /// 열을 순회한다.
    fn iter(slices: Self::Slices<'_>) -> Self::Iter<'_>;

    /// `row`번째 엔티티의 값.
    fn get(slices: Self::Slices<'_>, row: usize) -> Option<Self::Item<'_>>;

    /// 열들을 `mid`행에서 둘로 나눈다 (병렬 순회: 조각마다 다른 워커가 맡는다).
    fn split_at(slices: Self::Slices<'_>, mid: usize) -> (Self::Slices<'_>, Self::Slices<'_>);
}

/// 읽기만 하는 쿼리 (`&T`, `Entity`와 그 튜플). `Query::iter(&self)`·`get(&self)`에 쓴다.
pub trait ReadOnlyQueryData: QueryData {
    /// 공유 참조로부터 같은 열을 다시 빌린다.
    fn shared<'a>(slices: &'a Self::Slices<'_>) -> Self::Slices<'a>;
}

fn id_of<T: Component>(components: &Components) -> ComponentId {
    let Some(id) = components.id::<T>() else {
        engine_diag::engine_check_no_entry!("쿼리 대상 컴포넌트가 등록되지 않았습니다");
    };
    id
}

impl<T: Component> QueryData for &T {
    type Item<'w> = &'w T;
    type Slices<'w> = &'w [T];
    type Iter<'w> = std::slice::Iter<'w, T>;

    fn required(components: &Components, out: &mut ComponentList) -> bool {
        components.id::<T>().map(|id| out.push(id)).is_some()
    }

    fn access(components: &mut Components, access: &mut Access) {
        let id = components.register::<T>();
        access.read(id, std::any::type_name::<T>());
    }

    fn fetch<'w>(parts: &mut ArchetypeParts<'_, 'w>, components: &Components) -> Self::Slices<'w> {
        let column = parts.take_ref(id_of::<T>(components));
        let Some(typed) = column.as_any().downcast_ref::<TypedColumn<T>>() else {
            engine_diag::engine_check_no_entry!("열 타입이 컴포넌트 타입과 다릅니다");
        };
        &typed.0
    }

    fn reborrow<'a>(slices: &'a mut Self::Slices<'_>) -> Self::Slices<'a> {
        slices
    }

    fn iter(slices: Self::Slices<'_>) -> Self::Iter<'_> {
        slices.iter()
    }

    fn get(slices: Self::Slices<'_>, row: usize) -> Option<Self::Item<'_>> {
        slices.get(row)
    }

    fn split_at(slices: Self::Slices<'_>, mid: usize) -> (Self::Slices<'_>, Self::Slices<'_>) {
        slices.split_at(mid)
    }
}

impl<T: Component> ReadOnlyQueryData for &T {
    fn shared<'a>(slices: &'a Self::Slices<'_>) -> Self::Slices<'a> {
        slices
    }
}

impl<T: Component> QueryData for &mut T {
    type Item<'w> = &'w mut T;
    type Slices<'w> = &'w mut [T];
    type Iter<'w> = std::slice::IterMut<'w, T>;

    fn required(components: &Components, out: &mut ComponentList) -> bool {
        components.id::<T>().map(|id| out.push(id)).is_some()
    }

    fn access(components: &mut Components, access: &mut Access) {
        let id = components.register::<T>();
        access.write(id, std::any::type_name::<T>());
    }

    fn fetch<'w>(parts: &mut ArchetypeParts<'_, 'w>, components: &Components) -> Self::Slices<'w> {
        let column = parts.take_mut(id_of::<T>(components));
        let Some(typed) = column.as_any_mut().downcast_mut::<TypedColumn<T>>() else {
            engine_diag::engine_check_no_entry!("열 타입이 컴포넌트 타입과 다릅니다");
        };
        &mut typed.0
    }

    fn reborrow<'a>(slices: &'a mut Self::Slices<'_>) -> Self::Slices<'a> {
        slices
    }

    fn iter(slices: Self::Slices<'_>) -> Self::Iter<'_> {
        slices.iter_mut()
    }

    fn get(slices: Self::Slices<'_>, row: usize) -> Option<Self::Item<'_>> {
        slices.get_mut(row)
    }

    fn split_at(slices: Self::Slices<'_>, mid: usize) -> (Self::Slices<'_>, Self::Slices<'_>) {
        slices.split_at_mut(mid)
    }
}

impl QueryData for Entity {
    type Item<'w> = Entity;
    type Slices<'w> = &'w [Entity];
    type Iter<'w> = std::iter::Copied<std::slice::Iter<'w, Entity>>;

    fn required(_components: &Components, _out: &mut ComponentList) -> bool {
        true
    }

    fn access(_components: &mut Components, _access: &mut Access) {}

    fn fetch<'w>(parts: &mut ArchetypeParts<'_, 'w>, _components: &Components) -> Self::Slices<'w> {
        parts.entities
    }

    fn reborrow<'a>(slices: &'a mut Self::Slices<'_>) -> Self::Slices<'a> {
        slices
    }

    fn iter(slices: Self::Slices<'_>) -> Self::Iter<'_> {
        slices.iter().copied()
    }

    fn get(slices: Self::Slices<'_>, row: usize) -> Option<Self::Item<'_>> {
        slices.get(row).copied()
    }

    fn split_at(slices: Self::Slices<'_>, mid: usize) -> (Self::Slices<'_>, Self::Slices<'_>) {
        slices.split_at(mid)
    }
}

impl ReadOnlyQueryData for Entity {
    fn shared<'a>(slices: &'a Self::Slices<'_>) -> Self::Slices<'a> {
        slices
    }
}

/// 튜플 쿼리의 반복자: 각 요소 반복자를 나란히 진행한다.
pub struct TupleIter<T>(T);

macro_rules! tuple_query {
    ($($name:ident),+) => {
        #[expect(non_snake_case, reason = "매크로가 타입 이름을 변수 이름으로 재사용")]
        impl<$($name: QueryData),+> QueryData for ($($name,)+) {
            type Item<'w> = ($($name::Item<'w>,)+);
            type Slices<'w> = ($($name::Slices<'w>,)+);
            type Iter<'w> = TupleIter<($($name::Iter<'w>,)+)>;

            fn required(components: &Components, out: &mut ComponentList) -> bool {
                $( $name::required(components, out) )&&+
            }

            fn access(components: &mut Components, access: &mut Access) {
                $( $name::access(components, access); )+
            }

            fn fetch<'w>(parts: &mut ArchetypeParts<'_, 'w>, components: &Components) -> Self::Slices<'w> {
                ($($name::fetch(parts, components),)+)
            }

            fn reborrow<'a>(slices: &'a mut Self::Slices<'_>) -> Self::Slices<'a> {
                let ($($name,)+) = slices;
                ($($name::reborrow($name),)+)
            }

            fn iter(slices: Self::Slices<'_>) -> Self::Iter<'_> {
                let ($($name,)+) = slices;
                TupleIter(($($name::iter($name),)+))
            }

            fn get(slices: Self::Slices<'_>, row: usize) -> Option<Self::Item<'_>> {
                let ($($name,)+) = slices;
                Some(($($name::get($name, row)?,)+))
            }

            fn split_at(slices: Self::Slices<'_>, mid: usize) -> (Self::Slices<'_>, Self::Slices<'_>) {
                let ($($name,)+) = slices;
                $( let $name = $name::split_at($name, mid); )+
                (($($name.0,)+), ($($name.1,)+))
            }
        }

        #[expect(non_snake_case, reason = "매크로가 타입 이름을 변수 이름으로 재사용")]
        impl<$($name: ReadOnlyQueryData),+> ReadOnlyQueryData for ($($name,)+) {
            fn shared<'a>(slices: &'a Self::Slices<'_>) -> Self::Slices<'a> {
                let ($($name,)+) = slices;
                ($($name::shared($name),)+)
            }
        }

        impl<$($name: Iterator),+> Iterator for TupleIter<($($name,)+)> {
            type Item = ($($name::Item,)+);

            #[expect(non_snake_case, reason = "매크로가 타입 이름을 변수 이름으로 재사용")]
            fn next(&mut self) -> Option<Self::Item> {
                let ($($name,)+) = &mut self.0;
                Some(($($name.next()?,)+))
            }
        }
    };
}

tuple_query!(A);
tuple_query!(A, B);
tuple_query!(A, B, C);
tuple_query!(A, B, C, D);
tuple_query!(A, B, C, D, E);
tuple_query!(A, B, C, D, E, F);
tuple_query!(A, B, C, D, E, F, G);
tuple_query!(A, B, C, D, E, F, G, H);

/// 쿼리 필터: 값을 가져오지 않고 아키타입을 거르기만 한다.
pub trait QueryFilter {
    /// 이 아키타입을 순회 대상에 넣을지. `has`는 아키타입에 컴포넌트가 있는지 알려준다.
    fn matches(has: &dyn Fn(ComponentId) -> bool, components: &Components) -> bool;

    /// 반드시 있어야 하는 컴포넌트(`with`)와 없어야 하는 컴포넌트(`without`)를 기록한다.
    /// 시스템 등록 때 두 쿼리가 **같은 엔티티를 절대 함께 고를 수 없는지** 판단하는 데 쓴다.
    fn filter_access(
        components: &mut Components,
        with: &mut ComponentList,
        without: &mut ComponentList,
    );
}

impl QueryFilter for () {
    fn matches(_has: &dyn Fn(ComponentId) -> bool, _components: &Components) -> bool {
        true
    }

    fn filter_access(_: &mut Components, _: &mut ComponentList, _: &mut ComponentList) {}
}

/// `T`를 가진 엔티티만.
pub struct With<T>(PhantomData<T>);

/// `T`가 없는 엔티티만.
pub struct Without<T>(PhantomData<T>);

impl<T: Component> QueryFilter for With<T> {
    fn matches(has: &dyn Fn(ComponentId) -> bool, components: &Components) -> bool {
        components.id::<T>().is_some_and(has)
    }

    fn filter_access(
        components: &mut Components,
        with: &mut ComponentList,
        _without: &mut ComponentList,
    ) {
        with.push(components.register::<T>());
    }
}

impl<T: Component> QueryFilter for Without<T> {
    fn matches(has: &dyn Fn(ComponentId) -> bool, components: &Components) -> bool {
        !components.id::<T>().is_some_and(has)
    }

    fn filter_access(
        components: &mut Components,
        _with: &mut ComponentList,
        without: &mut ComponentList,
    ) {
        without.push(components.register::<T>());
    }
}

macro_rules! tuple_filter {
    ($($name:ident),+) => {
        impl<$($name: QueryFilter),+> QueryFilter for ($($name,)+) {
            fn matches(has: &dyn Fn(ComponentId) -> bool, components: &Components) -> bool {
                $( $name::matches(has, components) )&&+
            }

            fn filter_access(
                components: &mut Components,
                with: &mut ComponentList,
                without: &mut ComponentList,
            ) {
                $( $name::filter_access(components, with, without); )+
            }
        }
    };
}

tuple_filter!(A);
tuple_filter!(A, B);
tuple_filter!(A, B, C);
tuple_filter!(A, B, C, D);

/// 아키타입이 쿼리 조건(필요 컴포넌트 + 필터)에 맞는지.
pub(crate) fn archetype_matches<F: QueryFilter>(
    parts: &ArchetypeParts<'_, '_>,
    required: &[ComponentId],
    components: &Components,
) -> bool {
    !parts.entities.is_empty()
        && required.iter().all(|&id| parts.contains(id))
        && F::matches(&|id| parts.contains(id), components)
}

/// 월드에서 직접 하는 쿼리의 반복자 ([`crate::World::query`]). 맞는 아키타입을 하나씩 열어 순회한다.
pub struct QueryIter<'w, Q: QueryData, F: QueryFilter = ()> {
    archetypes: std::slice::IterMut<'w, crate::archetype::Archetype>,
    components: &'w Components,
    /// 아키타입마다 다시 채워 쓰는 대여 상태 버퍼 (열 8개까지는 힙 할당 없음).
    slots: smallvec::SmallVec<[Slot<'w>; 8]>,
    required: ComponentList,
    current: Option<Q::Iter<'w>>,
    _filter: PhantomData<F>,
}

impl<'w, Q: QueryData, F: QueryFilter> QueryIter<'w, Q, F> {
    pub(crate) fn new(
        archetypes: &'w mut [crate::archetype::Archetype],
        components: &'w Components,
    ) -> Self {
        let mut required = ComponentList::new();
        // 등록조차 안 된 컴포넌트를 요청하면 맞는 아키타입이 있을 수 없다 → 빈 순회.
        let archetypes = if Q::required(components, &mut required) {
            archetypes
        } else {
            &mut []
        };
        Self {
            archetypes: archetypes.iter_mut(),
            components,
            slots: smallvec::SmallVec::new(),
            required,
            current: None,
            _filter: PhantomData,
        }
    }
}

impl<'w, Q: QueryData, F: QueryFilter> Iterator for QueryIter<'w, Q, F> {
    type Item = Q::Item<'w>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(current) = &mut self.current
                && let Some(item) = current.next()
            {
                return Some(item);
            }
            let archetype = self.archetypes.next()?;
            self.slots.clear();
            let view = archetype.lend(0, &mut self.slots);
            let mut parts = view.parts(&mut self.slots);
            if !archetype_matches::<F>(&parts, &self.required, self.components) {
                self.current = None;
                continue;
            }
            self.current = Some(Q::iter(Q::fetch(&mut parts, self.components)));
        }
    }
}
