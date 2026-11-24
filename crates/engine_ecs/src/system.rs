//! 시스템 매개변수: 시스템 함수가 필요한 것을 **인자로 선언**하면 엔진이 꺼내 준다.
//!
//! ```ignore
//! fn movement(time: Res<Time>, mut q: Query<(&mut Position, &Velocity)>) {
//!     for (pos, vel) in &mut q {
//!         pos.0 += vel.0 * time.delta_secs();
//!     }
//! }
//! fn cleanup(commands: &mut Commands, q: Query<(Entity, &Health)>) {
//!     for (e, hp) in &q { if hp.current <= 0.0 { commands.despawn(e); } }   // 시스템이 끝난 뒤 적용
//! }
//! app.add_systems(Stage::Update, movement);
//! ```
//!
//! | 매개변수 | 뜻 | UE 대응 |
//! |---|---|---|
//! | `Res<T>` / `ResMut<T>` | 리소스 읽기 / 쓰기 | `GetWorld()->GetSubsystem<T>()` |
//! | `Query<D, F>` | 컴포넌트 조합 순회 (`F` = `With`/`Without` 필터) | `TActorIterator` + `GetComponentByClass` |
//! | `&mut Commands` | 구조 변경 예약 (시스템이 끝난 뒤 적용) | 지연 `Destroy()`·`SpawnActor` |
//!
//! ## 어떻게 동작하나 (unsafe 없음)
//!
//! ```text
//! 등록 시: 매개변수마다 읽기·쓰기 대상을 Access에 기록 → 충돌(같은 컴포넌트를 쓰기 + 다른 접근)이면 즉시 에러
//! 실행 시: ① Res/ResMut — 월드에서 리소스를 잠시 꺼낸다 (소유권 이동)
//!          ② 월드를 아키타입·열 단위로 한 번 쪼갠다 (ArchetypeParts)
//!          ③ Query마다 필요한 열을 빌린다: 쓰기 열은 한 매개변수만, 읽기 열은 여럿이 함께
//!          ④ 함수 호출 → 꺼낸 리소스를 되돌리고 Commands를 적용
//! ```
//! 컴파일러의 빌림 규칙(`&mut`는 하나, `&`는 여럿)을 **열 단위**로 적용하는 것이라, 두 Query가
//! 서로 다른 컴포넌트를 쓰면 동시에 가질 수 있다. `bevy_ecs`는 같은 일을 `unsafe` 포인터로 한다.
//!
//! 예전 방식 `fn(&mut World)`(독점 시스템)도 그대로 쓸 수 있다.

use std::any::{TypeId, type_name};
use std::marker::PhantomData;
use std::ops::{Deref, DerefMut};

use smallvec::SmallVec;

use crate::archetype::{ArchetypeId, ArchetypeView, Slot};
use crate::commands::Commands;
use crate::component::{ComponentId, Components};
use crate::entity::{Entities, Entity};
use crate::query::{ComponentList, QueryData, QueryFilter, ReadOnlyQueryData, archetype_matches};
use crate::world::{Resource, World};

// ---------------------------------------------------------------- 접근 기록

/// 시스템이 무엇을 읽고 쓰는지. 등록 시 충돌 검사에 쓰고, M12 잡 시스템이 병렬 실행 판단에 쓴다.
///
/// 컴포넌트 접근은 그것을 요청한 쿼리의 조건(반드시 있는 것 / 없어야 하는 것)과 함께 기록한다.
/// 두 쿼리의 조건이 서로 배타적이면 (한쪽은 `X`가 반드시 있고 다른 쪽은 `Without<X>`) 같은 엔티티를
/// 함께 고를 수 없으므로, 같은 컴포넌트를 한쪽이 쓰더라도 충돌이 아니다.
///
/// ```ignore
/// // 허용: 플레이어 위치 읽기 + 플레이어가 아닌 적의 위치 쓰기
/// fn chase(p: Query<&Transform, With<Player>>, e: Query<&mut Transform, (With<Enemy>, Without<Player>)>) {}
/// // 거부: 플레이어이면서 적인 엔티티가 있을 수 있다 (With끼리는 배타적이지 않음)
/// fn chase(p: Query<&Transform, With<Player>>, e: Query<&mut Transform, With<Enemy>>) {}
/// ```
#[derive(Debug, Default, Clone)]
pub struct Access {
    /// (컴포넌트, 쓰기 여부, 이름, 조건 번호)
    components: Vec<(ComponentId, bool, &'static str, usize)>,
    resources: Vec<(TypeId, bool, &'static str)>,
    /// 쿼리별 조건 (반드시 있는 것, 없어야 하는 것). 0번은 "조건 없음".
    filters: Vec<(ComponentList, ComponentList)>,
    current: usize,
    conflicts: Vec<String>,
}

impl Access {
    /// 이후 기록하는 컴포넌트 접근이 이 조건의 쿼리에서 나온 것임을 알린다. [`Access::end_query`]로 끝낸다.
    pub fn begin_query(&mut self, with: ComponentList, without: ComponentList) {
        if self.filters.is_empty() {
            self.filters.push(Default::default());
        }
        self.filters.push((with, without));
        self.current = self.filters.len() - 1;
    }

    /// [`Access::begin_query`]를 끝낸다.
    pub fn end_query(&mut self) {
        self.current = 0;
    }

    /// 두 조건이 같은 엔티티를 함께 고를 수 없는지.
    fn disjoint(&self, a: usize, b: usize) -> bool {
        let (Some((with_a, without_a)), Some((with_b, without_b))) =
            (self.filters.get(a), self.filters.get(b))
        else {
            return false;
        };
        with_a.iter().any(|id| without_b.contains(id))
            || with_b.iter().any(|id| without_a.contains(id))
    }

    /// 컴포넌트 읽기.
    pub fn read(&mut self, id: ComponentId, name: &'static str) {
        self.add_component(id, false, name);
    }

    /// 컴포넌트 쓰기.
    pub fn write(&mut self, id: ComponentId, name: &'static str) {
        self.add_component(id, true, name);
    }

    fn add_component(&mut self, id: ComponentId, write: bool, name: &'static str) {
        let current = self.current;
        let clash = self.components.iter().any(|&(k, w, _, filter)| {
            k == id && (w || write) && (filter == current || !self.disjoint(filter, current))
        });
        if clash {
            self.conflicts.push(format!(
                "`{name}`를 쓰기(&mut)와 다른 접근으로 동시에 요청 (두 쿼리가 같은 엔티티를 고를 수 있음 — 한쪽에 `Without<..>`를 붙이면 배타적이 된다)"
            ));
        }
        self.components.push((id, write, name, current));
    }

    /// 리소스 읽기.
    pub fn read_resource(&mut self, id: TypeId, name: &'static str) {
        self.add_resource(id, false, name);
    }

    /// 리소스 쓰기.
    pub fn write_resource(&mut self, id: TypeId, name: &'static str) {
        self.add_resource(id, true, name);
    }

    fn add_resource(&mut self, id: TypeId, write: bool, name: &'static str) {
        if self
            .resources
            .iter()
            .any(|(k, w, _)| *k == id && (*w || write))
        {
            self.conflicts.push(format!(
                "`{name}`를 쓰기(ResMut)와 다른 접근으로 동시에 요청"
            ));
        }
        self.resources.push((id, write, name));
    }

    /// 충돌 목록 (비어 있으면 문제없음).
    #[must_use]
    pub fn conflicts(&self) -> &[String] {
        &self.conflicts
    }

    /// 쓰는 컴포넌트 이름 목록 (진단용).
    pub fn writes(&self) -> impl Iterator<Item = &'static str> + '_ {
        let components = self.components.iter().map(|(_, w, n, _)| (*w, *n));
        let resources = self.resources.iter().map(|(_, w, n)| (*w, *n));
        components
            .chain(resources)
            .filter(|(w, _)| *w)
            .map(|(_, n)| n)
    }
}

// ---------------------------------------------------------------- 실행 문맥

/// 시스템 한 번 실행 동안 쪼갠 월드: 아키타입마다 열 대여 상태.
pub struct SystemCtx<'w> {
    pub(crate) views: Vec<ArchetypeView<'w>>,
    pub(crate) slots: Vec<Slot<'w>>,
    pub(crate) entities: &'w Entities,
    pub(crate) components: &'w Components,
}

/// 실행 사이에 재사용하는 빈 버퍼 (할당만 남기고 내용은 비어 있음).
#[derive(Default)]
pub(crate) struct CtxBuffers {
    views: Vec<ArchetypeView<'static>>,
    slots: Vec<Slot<'static>>,
}

/// 빈 `Vec`의 할당을 다른 수명의 같은 모양 `Vec`으로 넘긴다 (unsafe 없이).
/// 빈 반복자를 `collect`하면 표준 라이브러리가 원래 할당을 그대로 재사용한다.
fn recycle<T, U>(mut buffer: Vec<T>) -> Vec<U> {
    buffer.clear();
    buffer.into_iter().filter_map(|_| None).collect()
}

impl CtxBuffers {
    fn lend<'w>(&mut self, world: &'w mut World) -> SystemCtx<'w> {
        world.split(
            recycle(std::mem::take(&mut self.views)),
            recycle(std::mem::take(&mut self.slots)),
        )
    }

    fn give_back(&mut self, ctx: SystemCtx<'_>) {
        self.views = recycle(ctx.views);
        self.slots = recycle(ctx.slots);
    }
}

// ---------------------------------------------------------------- 매개변수 트레이트

/// 시스템 함수의 인자가 될 수 있는 것.
pub trait SystemParam {
    /// 실행 사이에 유지되는 상태 (등록 시 한 번 만든다).
    type State: Send + 'static;
    /// 함수에 실제로 넘기는 값.
    type Item<'w, 's>;

    /// 상태를 만들고 접근을 기록한다 (컴포넌트 등록 포함).
    fn init(world: &mut World, access: &mut Access) -> Self::State;

    /// 실행 직전: 월드에서 필요한 것을 꺼낸다. `false`면 이번 실행을 건너뛴다 (리소스 없음 등).
    fn prepare(_state: &mut Self::State, _world: &mut World) -> bool {
        true
    }

    /// 쪼갠 월드에서 값을 만든다.
    fn fetch<'w, 's>(state: &'s mut Self::State, ctx: &mut SystemCtx<'w>) -> Self::Item<'w, 's>;

    /// 실행 직후: 꺼낸 것을 돌려놓고 예약된 변경을 적용한다. 건너뛴 경우에도 호출된다.
    fn finish(_state: &mut Self::State, _world: &mut World) {}

    /// 건너뛴 이유 (로그용).
    fn missing(_state: &Self::State) -> Option<&'static str> {
        None
    }
}

/// 매개변수 `P`가 함수에 넘겨질 때의 타입.
pub type SystemParamItem<'w, 's, P> = <P as SystemParam>::Item<'w, 's>;

// ---------------------------------------------------------------- Res / ResMut

/// 리소스 읽기 매개변수.
pub struct Res<'s, T: Resource>(&'s T);

/// 리소스 쓰기 매개변수.
pub struct ResMut<'s, T: Resource>(&'s mut T);

impl<T: Resource> Deref for Res<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.0
    }
}

impl<T: Resource> Deref for ResMut<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.0
    }
}

impl<T: Resource> DerefMut for ResMut<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        self.0
    }
}

/// `Res`·`ResMut`의 상태: 실행 동안 월드에서 꺼내 둔 리소스.
pub struct ResState<T>(Option<Box<T>>);

fn take_resource<T: Resource>(state: &mut ResState<T>, world: &mut World) -> bool {
    state.0 = world.take_resource_box::<T>();
    state.0.is_some()
}

fn put_resource<T: Resource>(state: &mut ResState<T>, world: &mut World) {
    if let Some(value) = state.0.take() {
        world.put_resource_box(value);
    }
}

impl<T: Resource> SystemParam for Res<'_, T> {
    type State = ResState<T>;
    type Item<'w, 's> = Res<'s, T>;

    fn init(_world: &mut World, access: &mut Access) -> Self::State {
        access.read_resource(TypeId::of::<T>(), type_name::<T>());
        ResState(None)
    }

    fn prepare(state: &mut Self::State, world: &mut World) -> bool {
        take_resource(state, world)
    }

    fn fetch<'w, 's>(state: &'s mut Self::State, _ctx: &mut SystemCtx<'w>) -> Self::Item<'w, 's> {
        let Some(value) = state.0.as_deref() else {
            engine_diag::engine_check_no_entry!("prepare 없이 Res를 꺼냈습니다");
        };
        Res(value)
    }

    fn finish(state: &mut Self::State, world: &mut World) {
        put_resource(state, world);
    }

    fn missing(state: &Self::State) -> Option<&'static str> {
        state.0.is_none().then(type_name::<T>)
    }
}

impl<T: Resource> SystemParam for ResMut<'_, T> {
    type State = ResState<T>;
    type Item<'w, 's> = ResMut<'s, T>;

    fn init(_world: &mut World, access: &mut Access) -> Self::State {
        access.write_resource(TypeId::of::<T>(), type_name::<T>());
        ResState(None)
    }

    fn prepare(state: &mut Self::State, world: &mut World) -> bool {
        take_resource(state, world)
    }

    fn fetch<'w, 's>(state: &'s mut Self::State, _ctx: &mut SystemCtx<'w>) -> Self::Item<'w, 's> {
        let Some(value) = state.0.as_deref_mut() else {
            engine_diag::engine_check_no_entry!("prepare 없이 ResMut를 꺼냈습니다");
        };
        ResMut(value)
    }

    fn finish(state: &mut Self::State, world: &mut World) {
        put_resource(state, world);
    }

    fn missing(state: &Self::State) -> Option<&'static str> {
        state.0.is_none().then(type_name::<T>)
    }
}

// ---------------------------------------------------------------- Commands

impl SystemParam for &mut Commands {
    type State = Commands;
    type Item<'w, 's> = &'s mut Commands;

    fn init(_world: &mut World, _access: &mut Access) -> Self::State {
        Commands::default()
    }

    fn fetch<'w, 's>(state: &'s mut Self::State, _ctx: &mut SystemCtx<'w>) -> Self::Item<'w, 's> {
        state
    }

    fn finish(state: &mut Self::State, world: &mut World) {
        state.apply(world);
    }
}

// ---------------------------------------------------------------- Query

struct Table<'w, D: QueryData> {
    archetype: ArchetypeId,
    entities: &'w [Entity],
    slices: D::Slices<'w>,
}

/// 결과표를 이 개수까지는 힙 없이 담는다 (맞는 아키타입 수).
const INLINE_TABLES: usize = 8;

/// 쿼리 매개변수: 조건에 맞는 엔티티의 컴포넌트를 순회한다. `F`는 필터 (`With<T>`, `Without<T>`, 튜플).
///
/// ```ignore
/// for (pos, vel) in &mut q { .. }            // 수정
/// for name in &names { .. }                  // 읽기 전용 쿼리는 &q로
/// if let Some(hp) = q.get_mut(entity) { .. } // 특정 엔티티
/// ```
pub struct Query<'w, D: QueryData, F: QueryFilter = ()> {
    tables: SmallVec<[Table<'w, D>; INLINE_TABLES]>,
    entities: &'w Entities,
    _filter: PhantomData<F>,
}

/// `Query`의 상태: 필요한 컴포넌트 번호.
pub struct QueryState {
    required: crate::query::ComponentList,
}

impl<D: QueryData + 'static, F: QueryFilter + 'static> SystemParam for Query<'_, D, F> {
    type State = QueryState;
    type Item<'w, 's> = Query<'w, D, F>;

    fn init(world: &mut World, access: &mut Access) -> Self::State {
        let mut with = ComponentList::new();
        let mut without = ComponentList::new();
        F::filter_access(world.components_mut(), &mut with, &mut without);
        // 접근 기록이 컴포넌트를 등록하므로, 등록을 먼저 마친 뒤 필요 목록을 만든다.
        D::access(world.components_mut(), &mut Access::default());
        let mut required = ComponentList::new();
        D::required(world.components(), &mut required);
        with.extend(required.iter().copied());
        access.begin_query(with, without);
        D::access(world.components_mut(), access);
        access.end_query();
        QueryState { required }
    }

    fn fetch<'w, 's>(state: &'s mut Self::State, ctx: &mut SystemCtx<'w>) -> Self::Item<'w, 's> {
        let components = ctx.components;
        let mut tables = SmallVec::new();
        for view in &ctx.views {
            let mut parts = view.parts(&mut ctx.slots);
            if archetype_matches::<F>(&parts, &state.required, components) {
                tables.push(Table {
                    archetype: view.id,
                    entities: view.entities,
                    slices: D::fetch(&mut parts, components),
                });
            }
        }
        Query {
            tables,
            entities: ctx.entities,
            _filter: PhantomData,
        }
    }
}

impl<'w, D: QueryData, F: QueryFilter> Query<'w, D, F> {
    /// 모든 결과를 수정 가능하게 순회한다.
    pub fn iter_mut(&mut self) -> QueryIterMut<'_, 'w, D> {
        QueryIterMut {
            tables: self.tables.iter_mut(),
            current: None,
        }
    }

    /// 특정 엔티티의 값 (수정 가능). 조건에 맞지 않으면 `None`.
    pub fn get_mut(&mut self, entity: Entity) -> Option<D::Item<'_>> {
        let location = self.entities.location(entity)?;
        let table = self
            .tables
            .iter_mut()
            .find(|t| t.archetype == location.archetype)?;
        D::get(D::reborrow(&mut table.slices), location.row)
    }

    /// 결과가 정확히 하나면 그 값 (수정 가능). 플레이어처럼 하나뿐인 엔티티용.
    pub fn single_mut(&mut self) -> Option<D::Item<'_>> {
        if self.count() != 1 {
            return None;
        }
        self.iter_mut().next()
    }

    /// 결과 수.
    #[must_use]
    pub fn count(&self) -> usize {
        self.tables.iter().map(|t| t.entities.len()).sum()
    }

    /// 결과가 없는지.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.count() == 0
    }

    /// 엔티티가 이 쿼리 조건에 맞는지.
    #[must_use]
    pub fn contains(&self, entity: Entity) -> bool {
        self.entities
            .location(entity)
            .is_some_and(|l| self.tables.iter().any(|t| t.archetype == l.archetype))
    }
}

impl<'w, D: ReadOnlyQueryData, F: QueryFilter> Query<'w, D, F> {
    /// 모든 결과를 읽기 전용으로 순회한다 (읽기 전용 쿼리만).
    #[must_use]
    pub fn iter(&self) -> QueryIterRef<'_, 'w, D> {
        QueryIterRef {
            tables: self.tables.iter(),
            current: None,
        }
    }

    /// 특정 엔티티의 값 (읽기 전용 쿼리만).
    #[must_use]
    pub fn get(&self, entity: Entity) -> Option<D::Item<'_>> {
        let location = self.entities.location(entity)?;
        let table = self
            .tables
            .iter()
            .find(|t| t.archetype == location.archetype)?;
        D::get(D::shared(&table.slices), location.row)
    }

    /// 결과가 정확히 하나면 그 값.
    #[must_use]
    pub fn single(&self) -> Option<D::Item<'_>> {
        if self.count() != 1 {
            return None;
        }
        self.iter().next()
    }
}

/// [`Query::iter_mut`]의 반복자.
pub struct QueryIterMut<'a, 'w, D: QueryData> {
    tables: std::slice::IterMut<'a, Table<'w, D>>,
    current: Option<D::Iter<'a>>,
}

impl<'a, D: QueryData> Iterator for QueryIterMut<'a, '_, D> {
    type Item = D::Item<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(current) = &mut self.current
                && let Some(item) = current.next()
            {
                return Some(item);
            }
            let table = self.tables.next()?;
            self.current = Some(D::iter(D::reborrow(&mut table.slices)));
        }
    }
}

/// [`Query::iter`]의 반복자.
pub struct QueryIterRef<'a, 'w, D: QueryData> {
    tables: std::slice::Iter<'a, Table<'w, D>>,
    current: Option<D::Iter<'a>>,
}

impl<'a, D: ReadOnlyQueryData> Iterator for QueryIterRef<'a, '_, D> {
    type Item = D::Item<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(current) = &mut self.current
                && let Some(item) = current.next()
            {
                return Some(item);
            }
            let table = self.tables.next()?;
            self.current = Some(D::iter(D::shared(&table.slices)));
        }
    }
}

impl<'a, 'w, D: QueryData, F: QueryFilter> IntoIterator for &'a mut Query<'w, D, F> {
    type Item = D::Item<'a>;
    type IntoIter = QueryIterMut<'a, 'w, D>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}

impl<'a, 'w, D: ReadOnlyQueryData, F: QueryFilter> IntoIterator for &'a Query<'w, D, F> {
    type Item = D::Item<'a>;
    type IntoIter = QueryIterRef<'a, 'w, D>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

// ---------------------------------------------------------------- 튜플

macro_rules! tuple_param {
    ($($P:ident),*) => {
        impl<$($P: SystemParam),*> SystemParam for ($($P,)*) {
            type State = ($($P::State,)*);
            type Item<'w, 's> = ($($P::Item<'w, 's>,)*);

            fn init(world: &mut World, access: &mut Access) -> Self::State {
                let _ = (&world, &access);
                ($($P::init(world, access),)*)
            }

            fn prepare(state: &mut Self::State, world: &mut World) -> bool {
                let _ = &world;
                let ($($P,)*) = state;
                // 앞의 것이 실패해도 모두 시도한다 (finish가 꺼낸 것을 모두 되돌릴 수 있게).
                let ok = true;
                $( let ok = $P::prepare($P, world) & ok; )*
                ok
            }

            fn fetch<'w, 's>(state: &'s mut Self::State, ctx: &mut SystemCtx<'w>) -> Self::Item<'w, 's> {
                let _ = &ctx;
                let ($($P,)*) = state;
                ($($P::fetch($P, ctx),)*)
            }

            fn finish(state: &mut Self::State, world: &mut World) {
                let _ = &world;
                let ($($P,)*) = state;
                $( $P::finish($P, world); )*
            }

            fn missing(state: &Self::State) -> Option<&'static str> {
                let ($($P,)*) = state;
                None$(.or_else(|| $P::missing($P)))*
            }
        }
    };
}

/// 매크로가 타입 이름(`A`, `B`..)을 변수 이름으로 재사용하므로 이 모듈에서만 이름 규칙 lint를 끈다.
#[expect(
    non_snake_case,
    clippy::unused_unit,
    reason = "매크로가 타입 이름을 변수 이름으로 재사용, 매개변수 없는 시스템은 빈 튜플"
)]
mod tuple_params {
    use super::{Access, SystemCtx, SystemParam, World};

    tuple_param!();
    tuple_param!(A);
    tuple_param!(A, B);
    tuple_param!(A, B, C);
    tuple_param!(A, B, C, D);
    tuple_param!(A, B, C, D, E);
    tuple_param!(A, B, C, D, E, F);
    tuple_param!(A, B, C, D, E, F, G);
    tuple_param!(A, B, C, D, E, F, G, H);
}

// ---------------------------------------------------------------- 함수 → 시스템

/// 매개변수를 받는 시스템 함수. `fn(P1, P2, ..)` 모양이면 자동으로 구현된다.
pub trait SystemParamFunction<Marker>: Send + 'static {
    /// 매개변수 묶음.
    type Param: SystemParam;
    /// 함수를 부른다.
    fn run(&mut self, param: SystemParamItem<'_, '_, Self::Param>);
}

macro_rules! impl_system_function {
    ($($P:ident),*) => {
        #[cfg(not(feature = "hotpatch"))]
        impl<Func, $($P: SystemParam),*> SystemParamFunction<fn($($P,)*)> for Func
        where
            Func: Send + 'static,
            for<'a> &'a mut Func: FnMut($($P),*) + FnMut($(SystemParamItem<$P>),*),
        {
            type Param = ($($P,)*);

            fn run(&mut self, param: SystemParamItem<'_, '_, ($($P,)*)>) {
                // 함수 타입을 매개변수 Item 타입으로 고정해 호출한다 (bevy_ecs와 같은 기법).
                fn call_inner<$($P),*>(mut f: impl FnMut($($P),*), $($P: $P),*) {
                    f($($P),*);
                }
                let ($($P,)*) = param;
                call_inner(self, $($P),*);
            }
        }

        /// 핫패치 빌드: 크기 0인 시스템 함수는 `HotFn`을 거쳐 부른다 → 패치된 본문이 실행된다.
        #[cfg(feature = "hotpatch")]
        impl<Func, $($P: SystemParam),*> SystemParamFunction<fn($($P,)*)> for Func
        where
            Func: Send + 'static + FnMut($(SystemParamItem<$P>),*),
            for<'a> &'a mut Func: FnMut($($P),*) + FnMut($(SystemParamItem<$P>),*),
        {
            type Param = ($($P,)*);

            fn run(&mut self, param: SystemParamItem<'_, '_, ($($P,)*)>) {
                fn call_inner<$($P),*>(mut f: impl FnMut($($P),*), $($P: $P),*) {
                    f($($P),*);
                }
                let ($($P,)*) = param;
                match engine_platform::hotpatch::zst_copy(&*self) {
                    Some(f) => subsecond::HotFn::current(f).call(($($P,)*)),
                    None => call_inner(self, $($P),*),
                }
            }
        }
    };
}

/// 위와 같은 이유로 이름 규칙 lint를 이 모듈에서만 끈다.
#[expect(
    non_snake_case,
    clippy::too_many_arguments,
    reason = "매크로가 타입 이름을 변수 이름으로 재사용, 매개변수 8개까지 지원"
)]
mod system_functions {
    use super::{SystemParam, SystemParamFunction, SystemParamItem};

    impl_system_function!();
    impl_system_function!(A);
    impl_system_function!(A, B);
    impl_system_function!(A, B, C);
    impl_system_function!(A, B, C, D);
    impl_system_function!(A, B, C, D, E);
    impl_system_function!(A, B, C, D, E, F);
    impl_system_function!(A, B, C, D, E, F, G);
    impl_system_function!(A, B, C, D, E, F, G, H);
}

/// 독점 시스템(`fn(&mut World)`)을 실행 함수로 감싼다. 핫패치 빌드에서는 크기 0인 함수를 `HotFn`으로 부른다.
mod hot {
    use super::World;

    #[cfg(not(feature = "hotpatch"))]
    pub(super) fn exclusive<F: FnMut(&mut World) + Send + 'static>(
        f: F,
    ) -> Box<dyn FnMut(&mut World) + Send> {
        Box::new(f)
    }

    #[cfg(feature = "hotpatch")]
    pub(super) fn exclusive<F: FnMut(&mut World) + Send + 'static>(
        mut f: F,
    ) -> Box<dyn FnMut(&mut World) + Send> {
        if size_of::<F>() != 0 {
            return Box::new(f);
        }
        Box::new(
            move |world: &mut World| match engine_platform::hotpatch::zst_copy(&f) {
                Some(copy) => subsecond::HotFn::current(copy).call((world,)),
                None => f(world),
            },
        )
    }
}

/// 실행 가능한 시스템 (등록 후).
pub struct BoxedSystem {
    /// 시스템 이름 (Rust 경로).
    pub name: &'static str,
    /// 실행 함수.
    pub run: Box<dyn FnMut(&mut World) + Send>,
    /// 핫패치(라이브 코딩 1단)로 본문을 바꿀 수 있는지: 함수 아이템이나 캡처 없는 클로저(크기 0)만 가능.
    /// 무언가를 캡처한 클로저는 subsecond가 함수 포인터로 오인해 패치를 조용히 무시한다 (`docs/spikes/subsecond.md`).
    pub hot_patchable: bool,
}

/// 시스템으로 바꿀 수 있는 것: `fn(&mut World)` 독점 시스템, 또는 매개변수를 받는 함수.
pub trait IntoSystem<Marker> {
    /// 월드에 맞춰 준비한다 (컴포넌트 등록, 접근 충돌 검사).
    fn into_system(self, world: &mut World) -> BoxedSystem;
}

/// `fn(&mut World)` 표식.
pub struct ExclusiveMarker;

/// 매개변수 함수 표식.
pub struct ParamMarker;

impl<F: FnMut(&mut World) + Send + 'static> IntoSystem<ExclusiveMarker> for F {
    fn into_system(self, _world: &mut World) -> BoxedSystem {
        BoxedSystem {
            name: type_name::<F>(),
            hot_patchable: size_of::<F>() == 0,
            run: hot::exclusive(self),
        }
    }
}

impl<Marker, F: SystemParamFunction<Marker>> IntoSystem<(ParamMarker, Marker)> for F {
    fn into_system(mut self, world: &mut World) -> BoxedSystem {
        let name = type_name::<F>();
        let mut access = Access::default();
        let mut state = F::Param::init(world, &mut access);
        engine_diag::engine_check!(
            access.conflicts().is_empty(),
            "시스템 `{name}`의 매개변수가 충돌합니다: {}",
            access.conflicts().join("; ")
        );
        let mut warned = false;
        let mut buffers = CtxBuffers::default();
        BoxedSystem {
            name,
            hot_patchable: size_of::<F>() == 0,
            run: Box::new(move |world: &mut World| {
                if F::Param::prepare(&mut state, world) {
                    let mut ctx = buffers.lend(world);
                    let item = F::Param::fetch(&mut state, &mut ctx);
                    self.run(item);
                    buffers.give_back(ctx);
                } else if !warned {
                    warned = true;
                    engine_diag::__tracing::warn!(
                        system = name,
                        missing = F::Param::missing(&state).unwrap_or("?"),
                        "필요한 리소스가 없어 시스템을 건너뜁니다 (다음부터는 알리지 않음)"
                    );
                }
                F::Param::finish(&mut state, world);
            }),
        }
    }
}
