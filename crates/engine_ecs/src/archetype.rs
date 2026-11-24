//! 아키타입 저장소.
//!
//! 같은 컴포넌트 조합을 가진 엔티티끼리 한 "표"에 모은다. 컴포넌트 타입마다 열(column)이 하나씩 있고,
//! 열은 그 타입의 `Vec<T>`다. 같은 행 번호 = 같은 엔티티.
//!
//! ```text
//! 아키타입 [Position, Velocity]
//!   entities : [ e1,   e4,   e7  ]
//!   Position : [ p1,   p4,   p7  ]   ← Vec<Position>, 메모리에 연속
//!   Velocity : [ v1,   v4,   v7  ]   ← Vec<Velocity>
//! ```
//!
//! UE와 차이: UE는 액터마다 컴포넌트 객체가 흩어져 힙에 있다. 여기서는 같은 타입이 연속 배열이라
//! "모든 Velocity를 순회"가 캐시 친화적이다.
//!
//! **unsafe 없음**: 열은 `Box<dyn Column>`이고 `Any`로 `TypedColumn<T>`로 다운캐스트한다.
//! 다운캐스트는 아키타입당 한 번이라 순회 비용에 거의 영향이 없다.

use std::any::Any;
use std::collections::HashMap;

use crate::component::{Component, ComponentId, Components};
use crate::entity::Entity;

/// 아키타입 번호.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ArchetypeId(pub(crate) u32);

impl ArchetypeId {
    /// 빈 아키타입 (컴포넌트 없는 엔티티).
    pub const EMPTY: Self = Self(0);

    pub(crate) fn index(self) -> usize {
        self.0 as usize
    }
}

/// 타입이 지워진 열. 구현은 [`TypedColumn<T>`] 하나뿐이다.
pub trait Column: Any + Send + Sync {
    /// `TypedColumn<T>`로 다운캐스트하기 위한 변환.
    fn as_any(&self) -> &dyn Any;
    /// `TypedColumn<T>`로 다운캐스트하기 위한 변환 (수정 가능).
    fn as_any_mut(&mut self) -> &mut dyn Any;
    /// 행 수.
    fn len(&self) -> usize;
    /// `row`를 지우고 마지막 행을 그 자리로 옮긴다. 값은 drop.
    fn swap_remove_drop(&mut self, row: usize);
    /// `row`의 값을 꺼내 같은 타입의 다른 열 끝에 넣는다.
    fn swap_remove_into(&mut self, row: usize, dst: &mut dyn Column);
}

/// 실제 열: 컴포넌트 값의 연속 배열.
pub struct TypedColumn<T>(pub Vec<T>);

impl<T> Default for TypedColumn<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T: Component> Column for TypedColumn<T> {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn len(&self) -> usize {
        self.0.len()
    }
    fn swap_remove_drop(&mut self, row: usize) {
        self.0.swap_remove(row);
    }
    fn swap_remove_into(&mut self, row: usize, dst: &mut dyn Column) {
        let value = self.0.swap_remove(row);
        let Some(dst) = dst.as_any_mut().downcast_mut::<Self>() else {
            engine_diag::engine_check_no_entry!("다른 타입의 열로 값을 옮기려 했습니다");
        };
        dst.0.push(value);
    }
}

/// 같은 컴포넌트 조합을 가진 엔티티들의 표.
pub struct Archetype {
    id: ArchetypeId,
    components: Vec<ComponentId>,
    columns: Vec<Box<dyn Column>>,
    column_index: HashMap<ComponentId, usize>,
    entities: Vec<Entity>,
}

/// 열 하나의 대여 상태.
pub(crate) enum Slot<'w> {
    /// 아직 아무도 빌리지 않음.
    Free(&'w mut Box<dyn Column>),
    /// 읽기로 빌려줌 (읽기끼리는 여러 번 빌려줄 수 있다).
    Shared(&'w dyn Column),
    /// 쓰기로 빌려줌 (다시 빌려줄 수 없다).
    Taken,
}

/// 쿼리·시스템이 한 아키타입에서 열들을 동시에 빌릴 때 쓰는 조각.
///
/// 열마다 [`Slot`]으로 대여 상태를 기록한다: 쓰기는 한 번만, 읽기는 여러 번, 쓰기와 읽기는 함께 불가.
/// 컴파일러의 빌림 규칙(`&mut`는 하나, `&`는 여럿)을 열 단위로 실행 중에 적용하는 것이다.
/// 대여 상태(`slots`)는 바깥 버퍼의 한 구간이라 매 실행 새로 할당하지 않는다.
pub struct ArchetypeParts<'a, 'w> {
    pub(crate) entities: &'w [Entity],
    pub(crate) slots: &'a mut [Slot<'w>],
    pub(crate) column_index: &'w HashMap<ComponentId, usize>,
}

/// 아키타입 하나의 대여 정보 (대여 상태 버퍼에서 어디부터인지).
pub(crate) struct ArchetypeView<'w> {
    pub(crate) id: ArchetypeId,
    pub(crate) entities: &'w [Entity],
    pub(crate) column_index: &'w HashMap<ComponentId, usize>,
    pub(crate) first_slot: usize,
    pub(crate) slot_count: usize,
}

impl<'w> ArchetypeView<'w> {
    /// 대여 상태 버퍼에서 이 아키타입 구간을 잘라 조각을 만든다.
    pub(crate) fn parts<'a>(&self, slots: &'a mut [Slot<'w>]) -> ArchetypeParts<'a, 'w> {
        ArchetypeParts {
            entities: self.entities,
            slots: &mut slots[self.first_slot..self.first_slot + self.slot_count],
            column_index: self.column_index,
        }
    }
}

impl<'w> ArchetypeParts<'_, 'w> {
    /// 이 아키타입에 컴포넌트가 있는지.
    pub(crate) fn contains(&self, id: ComponentId) -> bool {
        self.column_index.contains_key(&id)
    }

    fn slot(&mut self, id: ComponentId) -> &mut Slot<'w> {
        let Some(slot) = self
            .column_index
            .get(&id)
            .and_then(|&i| self.slots.get_mut(i))
        else {
            engine_diag::engine_check_no_entry!("아키타입에 없는 열을 요청했습니다");
        };
        slot
    }

    /// 쓰기로 빌린다.
    pub(crate) fn take_mut(&mut self, id: ComponentId) -> &'w mut Box<dyn Column> {
        match std::mem::replace(self.slot(id), Slot::Taken) {
            Slot::Free(column) => column,
            Slot::Shared(_) | Slot::Taken => engine_diag::engine_check_no_entry!(
                "같은 컴포넌트를 쓰기와 다른 접근으로 동시에 빌렸습니다 (예: (&mut A, &A), 또는 두 Query가 같은 &mut A)"
            ),
        }
    }

    /// 읽기로 빌린다.
    pub(crate) fn take_ref(&mut self, id: ComponentId) -> &'w dyn Column {
        let slot = self.slot(id);
        match std::mem::replace(slot, Slot::Taken) {
            Slot::Free(column) => {
                let shared: &'w dyn Column = &**column;
                *slot = Slot::Shared(shared);
                shared
            }
            Slot::Shared(shared) => {
                *slot = Slot::Shared(shared);
                shared
            }
            Slot::Taken => engine_diag::engine_check_no_entry!(
                "쓰기로 빌린 컴포넌트를 읽기로 다시 빌렸습니다 (예: (&mut A, &A))"
            ),
        }
    }
}

impl Archetype {
    pub(crate) fn new(
        id: ArchetypeId,
        components: Vec<ComponentId>,
        registry: &Components,
    ) -> Self {
        let mut columns = Vec::with_capacity(components.len());
        let mut column_index = HashMap::with_capacity(components.len());
        for (i, &component) in components.iter().enumerate() {
            let Some(info) = registry.info(component) else {
                engine_diag::engine_check_no_entry!(
                    "등록되지 않은 컴포넌트로 아키타입을 만들려 했습니다"
                );
            };
            columns.push(info.new_column());
            column_index.insert(component, i);
        }
        Self {
            id,
            components,
            columns,
            column_index,
            entities: Vec::new(),
        }
    }

    /// 아키타입 번호.
    #[must_use]
    pub fn id(&self) -> ArchetypeId {
        self.id
    }

    /// 이 아키타입의 컴포넌트 목록 (정렬됨).
    #[must_use]
    pub fn components(&self) -> &[ComponentId] {
        &self.components
    }

    /// 이 아키타입에 속한 엔티티.
    #[must_use]
    pub fn entities(&self) -> &[Entity] {
        &self.entities
    }

    /// 엔티티 수.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entities.len()
    }

    /// 엔티티가 없는지.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entities.is_empty()
    }

    /// 컴포넌트를 포함하는지.
    #[must_use]
    pub fn contains(&self, id: ComponentId) -> bool {
        self.column_index.contains_key(&id)
    }

    pub(crate) fn column<T: Component>(&self, id: ComponentId) -> Option<&Vec<T>> {
        let column = self.columns.get(*self.column_index.get(&id)?)?;
        column
            .as_any()
            .downcast_ref::<TypedColumn<T>>()
            .map(|c| &c.0)
    }

    pub(crate) fn column_mut<T: Component>(&mut self, id: ComponentId) -> Option<&mut Vec<T>> {
        let column = self.columns.get_mut(*self.column_index.get(&id)?)?;
        column
            .as_any_mut()
            .downcast_mut::<TypedColumn<T>>()
            .map(|c| &mut c.0)
    }

    /// 이 아키타입을 대여 정보와 열 대여 상태로 나눈다. 대여 상태는 `slots` 끝에 붙인다.
    pub(crate) fn lend<'w>(
        &'w mut self,
        first_slot: usize,
        slots: &mut impl Extend<Slot<'w>>,
    ) -> ArchetypeView<'w> {
        let slot_count = self.columns.len();
        slots.extend(self.columns.iter_mut().map(Slot::Free));
        ArchetypeView {
            id: self.id,
            entities: &self.entities,
            column_index: &self.column_index,
            first_slot,
            slot_count,
        }
    }

    /// 불변식: 모든 열의 길이 = 엔티티 수. 디버그 빌드에서만 검사한다 (`checkSlow`).
    pub(crate) fn debug_check_consistent(&self) {
        engine_diag::engine_debug_check!(
            self.columns.iter().all(|c| c.len() == self.entities.len()),
            "아키타입 {:?}의 열 길이가 엔티티 수({})와 다릅니다",
            self.id,
            self.entities.len()
        );
    }

    /// 엔티티 행을 추가한다. 열에 값은 호출자가 먼저 넣어야 한다.
    pub(crate) fn push_entity(&mut self, entity: Entity) -> usize {
        self.entities.push(entity);
        self.entities.len() - 1
    }

    /// 행을 지운다 (값 drop). 마지막 행이 `row`로 옮겨졌으면 그 엔티티를 돌려준다.
    pub(crate) fn swap_remove_drop(&mut self, row: usize) -> Option<Entity> {
        for column in &mut self.columns {
            column.swap_remove_drop(row);
        }
        self.entities.swap_remove(row);
        self.entities.get(row).copied()
    }

    /// 행을 `dst` 아키타입으로 옮긴다. `dst`에 없는 열의 값은 drop, `skip` 열은 호출자가 이미 꺼냈다.
    /// 돌려주는 값: (`dst`에서의 새 행, 이 아키타입에서 `row`로 옮겨진 엔티티).
    pub(crate) fn move_row_to(
        &mut self,
        row: usize,
        dst: &mut Self,
        skip: Option<ComponentId>,
    ) -> (usize, Option<Entity>) {
        for (i, column) in self.columns.iter_mut().enumerate() {
            let id = self.components[i];
            if Some(id) == skip {
                continue;
            }
            match dst.column_index.get(&id) {
                Some(&j) => column.swap_remove_into(row, dst.columns[j].as_mut()),
                None => column.swap_remove_drop(row),
            }
        }
        let entity = self.entities.swap_remove(row);
        let new_row = dst.push_entity(entity);
        (new_row, self.entities.get(row).copied())
    }
}
