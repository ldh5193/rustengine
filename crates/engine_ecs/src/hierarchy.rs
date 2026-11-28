//! 부모-자식 관계 (설계 §4.14).
//!
//! ```text
//! 자식: ChildOf(부모)        ← 진짜 데이터 (이것만 씬에 저장)
//! 부모: Children([a, b, c])  ← 월드가 자동으로 유지하는 파생 데이터 (직접 수정 불가)
//! ```
//!
//! UE 대응: `AttachToComponent` / `USceneComponent`의 부모-자식 트리.
//! 차이점: 액터 안의 컴포넌트 트리와 액터 간 부착이 따로 있지 않고, 엔티티 간 관계 하나로 통일.
//! 진실의 원천이 `ChildOf` 하나라서 양쪽 정보가 어긋날 수 없다.
//!
//! 어긋남을 막는 방법:
//! - 두 컴포넌트 모두 바깥에서 만들 수 없다 (필드 비공개, `Default`·`Clone` 없음).
//!   부모 지정은 [`World::set_parent`] / [`Commands::set_parent`](crate::Commands::set_parent)로만.
//! - 일반 `insert`·`remove`·`spawn`으로 들어온 `ChildOf`·`Children`도 계층 메서드로 돌린다
//!   (`insert(ChildOf)` = `set_parent`, `remove::<ChildOf>` = `remove_parent`,
//!   `remove::<Children>` = 자식들을 루트로, `insert(Children)` = 무시).
//! - `&mut ChildOf`·`&mut Children`으로 값을 바꿔치기하지 말 것 (읽기 전용으로 쓴다).

use crate::{Component, Entity, World};

/// 이 엔티티의 부모. [`World::set_parent`]로만 생긴다.
#[derive(Debug, PartialEq, Eq)]
pub struct ChildOf(Entity);

impl Component for ChildOf {}

impl ChildOf {
    /// 부모 엔티티.
    #[must_use]
    pub fn parent(&self) -> Entity {
        self.0
    }
}

/// 이 엔티티의 자식 목록 (추가 순서). 월드가 유지하므로 읽기만 한다.
#[derive(Debug, PartialEq, Eq)]
pub struct Children(Vec<Entity>);

impl Component for Children {}

impl Children {
    /// 자식 목록.
    #[must_use]
    pub fn as_slice(&self) -> &[Entity] {
        &self.0
    }
}

/// 부모 지정 실패.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum HierarchyError {
    /// 엔티티가 없음.
    #[error("엔티티 {0}이(가) 없습니다")]
    NotAlive(Entity),
    /// 자기 자신을 부모로 지정.
    #[error("엔티티 {0}을(를) 자기 자신의 부모로 지정할 수 없습니다")]
    SelfParent(Entity),
    /// 순환 (자손을 부모로 지정).
    #[error("{child}의 부모를 {parent}(으)로 하면 순환이 생깁니다")]
    Cycle {
        /// 자식.
        child: Entity,
        /// 부모 후보.
        parent: Entity,
    },
}

impl World {
    /// 부모를 지정한다. 기존 부모가 있으면 옮긴다.
    ///
    /// # Errors
    /// 엔티티가 없거나, 자기 자신이거나, 순환이 생기면 [`HierarchyError`].
    pub fn set_parent(&mut self, child: Entity, parent: Entity) -> Result<(), HierarchyError> {
        for e in [child, parent] {
            if !self.contains(e) {
                return Err(HierarchyError::NotAlive(e));
            }
        }
        if child == parent {
            return Err(HierarchyError::SelfParent(child));
        }
        // 조상을 따라 올라가며 child를 찾는다. 불변식이 지켜지면 순환은 없지만,
        // 만에 하나 깨져 있어도 무한 루프에 빠지지 않도록 걸음 수를 엔티티 수로 제한한다.
        let mut cursor = Some(parent);
        let mut steps = 0_usize;
        let limit = self.entity_count();
        while let Some(current) = cursor {
            if current == child || steps > limit {
                return Err(HierarchyError::Cycle { child, parent });
            }
            steps += 1;
            cursor = self.parent(current);
        }
        self.detach_from_parent(child);
        self.insert_raw(child, ChildOf(parent));
        if let Some(children) = self.get_mut::<Children>(parent) {
            children.0.push(child);
        } else {
            self.insert_raw(parent, Children(vec![child]));
        }
        Ok(())
    }

    /// 부모에서 떼어 루트로 만든다.
    pub fn remove_parent(&mut self, child: Entity) {
        self.take_parent(child);
    }

    /// 부모.
    #[must_use]
    pub fn parent(&self, entity: Entity) -> Option<Entity> {
        self.get::<ChildOf>(entity).map(ChildOf::parent)
    }

    /// 자식 목록 (없으면 빈 슬라이스).
    #[must_use]
    pub fn children(&self, entity: Entity) -> &[Entity] {
        self.get::<Children>(entity).map_or(&[], Children::as_slice)
    }

    /// 엔티티와 모든 자손을 삭제한다 (설계 §4.14의 기본 삭제 방식).
    pub fn despawn_recursive(&mut self, entity: Entity) -> bool {
        if !self.contains(entity) {
            return false;
        }
        self.detach_from_parent(entity);
        let mut stack = vec![entity];
        let mut all = Vec::new();
        while let Some(e) = stack.pop() {
            stack.extend_from_slice(self.children(e));
            all.push(e);
        }
        for e in all {
            self.despawn(e);
        }
        true
    }

    fn detach_from_parent(&mut self, child: Entity) {
        if let Some(parent) = self.parent(child)
            && let Some(children) = self.get_mut::<Children>(parent)
        {
            children.0.retain(|&c| c != child);
            if children.0.is_empty() {
                self.remove_raw::<Children>(parent);
            }
        }
    }

    /// 부모에서 떼고 `ChildOf`를 빼서 돌려준다 (`remove::<ChildOf>`의 실제 동작).
    pub(crate) fn take_parent(&mut self, child: Entity) -> Option<ChildOf> {
        self.detach_from_parent(child);
        self.remove_raw::<ChildOf>(child)
    }

    /// 자식들을 모두 루트로 만들고 `Children`을 빼서 돌려준다 (`remove::<Children>`의 실제 동작).
    pub(crate) fn take_children(&mut self, parent: Entity) -> Option<Children> {
        let children = self.remove_raw::<Children>(parent)?;
        for &child in &children.0 {
            self.remove_raw::<ChildOf>(child);
        }
        Some(children)
    }

    /// 일반 `insert`로 들어온 `ChildOf`: `set_parent`로 돌린다. 실패하면 `false`.
    pub(crate) fn insert_child_of(&mut self, child: Entity, value: &ChildOf) -> bool {
        match self.set_parent(child, value.0) {
            Ok(()) => true,
            Err(error) => {
                tracing::warn!(%error, "ChildOf 삽입을 거부했습니다");
                false
            }
        }
    }

    /// `spawn` 번들에 `ChildOf`·`Children`이 들어 있었을 때 계층을 바로잡는다.
    pub(crate) fn fix_spawned_hierarchy(&mut self, entity: Entity) {
        if self.remove_raw::<Children>(entity).is_some() {
            tracing::warn!(%entity, "스폰 번들의 Children은 무시합니다 (파생 데이터)");
        }
        if let Some(value) = self.remove_raw::<ChildOf>(entity) {
            self.insert_child_of(entity, &value);
        }
    }

    /// 삭제 직전 정리: 부모 목록에서 빠지고, 자식들은 루트가 된다.
    pub(crate) fn detach_before_despawn(&mut self, entity: Entity) {
        self.detach_from_parent(entity);
        self.take_children(entity);
    }
}
