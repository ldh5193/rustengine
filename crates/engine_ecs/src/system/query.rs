//! `Query` 매개변수: 일치하는 아키타입 표를 돌며 순차·병렬로 순회한다.

use std::marker::PhantomData;

use smallvec::SmallVec;

use crate::archetype::ArchetypeId;
use crate::entity::{Entities, Entity};
use crate::query::{ComponentList, QueryData, QueryFilter, ReadOnlyQueryData, archetype_matches};
use crate::world::World;

use super::{Access, SystemCtx, SystemParam};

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
    _filter: PhantomData<fn() -> F>,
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
        // `access`가 컴포넌트를 등록하므로 필요 목록보다 먼저 부른다.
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

    /// 결과가 정확히 하나면 그 값 (수정 가능).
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

/// 병렬 순회에서 한 조각의 최소 행 수.
pub const PAR_CHUNK_MIN: usize = 256;

/// 조각 크기: 워커마다 4조각쯤.
fn par_chunk(rows: usize) -> Option<usize> {
    let threads = engine_platform::jobs::threads();
    (threads > 1 && rows >= PAR_CHUNK_MIN * 2).then(|| (rows / (threads * 4)).max(PAR_CHUNK_MIN))
}

/// 표의 열들을 `chunk`행씩 잘라 `out`에 넣는다.
fn chunk_slices<'a, D: QueryData>(
    mut rest: D::Slices<'a>,
    mut len: usize,
    chunk: usize,
    out: &mut SmallVec<[Option<D::Slices<'a>>; 32]>,
) {
    while len > chunk {
        let (head, tail) = D::split_at(rest, chunk);
        out.push(Some(head));
        rest = tail;
        len -= chunk;
    }
    if len > 0 {
        out.push(Some(rest));
    }
}

impl<D: QueryData, F: QueryFilter> Query<'_, D, F> {
    /// 모든 결과를 여러 워커에서 나눠 수정한다. `f`는 그 엔티티의 값만 바꿔야 한다.
    ///
    /// ```ignore
    /// fn integrate(time: Res<Time>, mut q: Query<(&mut Pos, &Vel)>) {
    ///     let dt = time.delta_secs();
    ///     q.par_for_each_mut(|(pos, vel)| pos.0 += vel.0 * dt);
    /// }
    /// ```
    pub fn par_for_each_mut(&mut self, f: impl Fn(D::Item<'_>) + Sync) {
        let Some(chunk) = par_chunk(self.count()) else {
            for item in self.iter_mut() {
                f(item);
            }
            return;
        };
        let mut chunks: SmallVec<[Option<D::Slices<'_>>; 32]> = SmallVec::new();
        for table in &mut self.tables {
            let len = table.entities.len();
            chunk_slices::<D>(D::reborrow(&mut table.slices), len, chunk, &mut chunks);
        }
        engine_platform::jobs::for_each(&mut chunks, &|slices| {
            if let Some(slices) = slices.take() {
                D::iter(slices).for_each(&f);
            }
        });
    }
}

impl<'w, D: ReadOnlyQueryData, F: QueryFilter> Query<'w, D, F> {
    /// 모든 결과를 여러 워커에서 나눠 읽는다. [`Query::par_for_each_mut`]의 읽기 전용판.
    pub fn par_for_each(&self, f: impl Fn(D::Item<'_>) + Sync) {
        let Some(chunk) = par_chunk(self.count()) else {
            for item in self {
                f(item);
            }
            return;
        };
        let mut chunks: SmallVec<[Option<D::Slices<'_>>; 32]> = SmallVec::new();
        for table in &self.tables {
            chunk_slices::<D>(
                D::shared(&table.slices),
                table.entities.len(),
                chunk,
                &mut chunks,
            );
        }
        engine_platform::jobs::for_each(&mut chunks, &|slices| {
            if let Some(slices) = slices.take() {
                D::iter(slices).for_each(&f);
            }
        });
    }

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
