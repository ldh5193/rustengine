//! 쿼리: "이 컴포넌트들을 가진 모든 엔티티"를 순회한다.
//!
//! ```ignore
//! for (pos, vel) in world.query::<(&mut Position, &Velocity)>() {
//!     pos.0 += vel.0 * dt;
//! }
//! ```
//!
//! UE 대응: `TActorIterator<AEnemy>` + `GetComponentByClass`를 엔티티마다 하는 대신,
//! 조건에 맞는 **아키타입(표)** 만 골라 열을 통째로 순회한다.
//!
//! 빌림 규칙: `&T`는 읽기, `&mut T`는 쓰기. 한 쿼리에서 같은 타입을 두 번 요청하면
//! (`(&mut A, &A)`) 실행 시 `engine_check!` 실패 — 같은 데이터를 동시에 읽고 쓰는 것을 막는다.

use std::marker::PhantomData;

use crate::archetype::{Archetype, ArchetypeParts, TypedColumn};
use crate::component::{Component, ComponentId, Components};
use crate::entity::Entity;

/// 쿼리로 가져올 수 있는 것: `&T`, `&mut T`, `Entity`, 그리고 이들의 튜플(최대 8개).
pub trait QueryData {
    /// 한 엔티티에 대해 돌려주는 값.
    type Item<'w>;
    /// 한 아키타입 안을 순회하는 반복자.
    type Iter<'w>: Iterator<Item = Self::Item<'w>>;

    /// 필요한 컴포넌트 번호를 `out`에 넣는다. 등록조차 안 된 타입이면 `false` (결과 없음).
    fn required(components: &Components, out: &mut Vec<ComponentId>) -> bool;

    /// 아키타입에서 열을 꺼내 반복자를 만든다.
    fn fetch<'w>(parts: &mut ArchetypeParts<'w>, components: &Components) -> Self::Iter<'w>;
}

fn id_of<T: Component>(components: &Components) -> ComponentId {
    let Some(id) = components.id::<T>() else {
        engine_diag::engine_check_no_entry!("쿼리 대상 컴포넌트가 등록되지 않았습니다");
    };
    id
}

impl<T: Component> QueryData for &T {
    type Item<'w> = &'w T;
    type Iter<'w> = std::slice::Iter<'w, T>;

    fn required(components: &Components, out: &mut Vec<ComponentId>) -> bool {
        components.id::<T>().map(|id| out.push(id)).is_some()
    }

    fn fetch<'w>(parts: &mut ArchetypeParts<'w>, components: &Components) -> Self::Iter<'w> {
        // &'w mut 로 꺼낸 열을 &'w (읽기 전용)로 낮춘다. 같은 열을 다른 요소가 다시 꺼낼 수 없으므로 안전.
        let column: &'w dyn crate::archetype::Column = &**parts.take(id_of::<T>(components));
        let Some(typed) = column.as_any().downcast_ref::<TypedColumn<T>>() else {
            engine_diag::engine_check_no_entry!("열 타입이 컴포넌트 타입과 다릅니다");
        };
        typed.0.iter()
    }
}

impl<T: Component> QueryData for &mut T {
    type Item<'w> = &'w mut T;
    type Iter<'w> = std::slice::IterMut<'w, T>;

    fn required(components: &Components, out: &mut Vec<ComponentId>) -> bool {
        components.id::<T>().map(|id| out.push(id)).is_some()
    }

    fn fetch<'w>(parts: &mut ArchetypeParts<'w>, components: &Components) -> Self::Iter<'w> {
        let column = parts.take(id_of::<T>(components));
        let Some(typed) = column.as_any_mut().downcast_mut::<TypedColumn<T>>() else {
            engine_diag::engine_check_no_entry!("열 타입이 컴포넌트 타입과 다릅니다");
        };
        typed.0.iter_mut()
    }
}

impl QueryData for Entity {
    type Item<'w> = Entity;
    type Iter<'w> = std::iter::Copied<std::slice::Iter<'w, Entity>>;

    fn required(_components: &Components, _out: &mut Vec<ComponentId>) -> bool {
        true
    }

    fn fetch<'w>(parts: &mut ArchetypeParts<'w>, _components: &Components) -> Self::Iter<'w> {
        parts.entities.iter().copied()
    }
}

/// 튜플 쿼리의 반복자: 각 요소 반복자를 나란히 진행한다.
pub struct TupleIter<T>(T);

macro_rules! tuple_query {
    ($($name:ident),+) => {
        impl<$($name: QueryData),+> QueryData for ($($name,)+) {
            type Item<'w> = ($($name::Item<'w>,)+);
            type Iter<'w> = TupleIter<($($name::Iter<'w>,)+)>;

            fn required(components: &Components, out: &mut Vec<ComponentId>) -> bool {
                $( $name::required(components, out) )&&+
            }

            fn fetch<'w>(parts: &mut ArchetypeParts<'w>, components: &Components) -> Self::Iter<'w> {
                TupleIter(($($name::fetch(parts, components),)+))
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
    /// 이 아키타입을 순회 대상에 넣을지.
    fn matches(archetype: &Archetype, components: &Components) -> bool;
}

impl QueryFilter for () {
    fn matches(_archetype: &Archetype, _components: &Components) -> bool {
        true
    }
}

/// `T`를 가진 엔티티만.
pub struct With<T>(PhantomData<T>);

/// `T`가 없는 엔티티만.
pub struct Without<T>(PhantomData<T>);

impl<T: Component> QueryFilter for With<T> {
    fn matches(archetype: &Archetype, components: &Components) -> bool {
        components
            .id::<T>()
            .is_some_and(|id| archetype.contains(id))
    }
}

impl<T: Component> QueryFilter for Without<T> {
    fn matches(archetype: &Archetype, components: &Components) -> bool {
        !components
            .id::<T>()
            .is_some_and(|id| archetype.contains(id))
    }
}

macro_rules! tuple_filter {
    ($($name:ident),+) => {
        impl<$($name: QueryFilter),+> QueryFilter for ($($name,)+) {
            fn matches(archetype: &Archetype, components: &Components) -> bool {
                $( $name::matches(archetype, components) )&&+
            }
        }
    };
}

tuple_filter!(A);
tuple_filter!(A, B);
tuple_filter!(A, B, C);
tuple_filter!(A, B, C, D);

/// 쿼리 반복자. 조건에 맞는 아키타입을 하나씩 열어 그 안을 순회한다.
pub struct QueryIter<'w, Q: QueryData, F: QueryFilter = ()> {
    archetypes: std::slice::IterMut<'w, Archetype>,
    components: &'w Components,
    required: Vec<ComponentId>,
    current: Option<Q::Iter<'w>>,
    _filter: PhantomData<F>,
}

impl<'w, Q: QueryData, F: QueryFilter> QueryIter<'w, Q, F> {
    pub(crate) fn new(archetypes: &'w mut [Archetype], components: &'w Components) -> Self {
        let mut required = Vec::new();
        // 등록조차 안 된 컴포넌트를 요청하면 맞는 아키타입이 있을 수 없다 → 빈 순회.
        let archetypes = if Q::required(components, &mut required) {
            archetypes
        } else {
            &mut []
        };
        Self {
            archetypes: archetypes.iter_mut(),
            components,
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
            if archetype.is_empty()
                || !self.required.iter().all(|&id| archetype.contains(id))
                || !F::matches(archetype, self.components)
            {
                self.current = None;
                continue;
            }
            let mut parts = archetype.parts();
            self.current = Some(Q::fetch(&mut parts, self.components));
        }
    }
}
