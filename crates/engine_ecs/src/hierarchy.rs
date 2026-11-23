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

use crate::{Component, Entity, World};

/// 이 엔티티의 부모.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChildOf(pub Entity);

impl Component for ChildOf {}

/// 이 엔티티의 자식 목록 (추가 순서). 월드가 유지하므로 읽기만 한다.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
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
        let mut cursor = Some(parent);
        while let Some(current) = cursor {
            if current == child {
                return Err(HierarchyError::Cycle { child, parent });
            }
            cursor = self.parent(current);
        }
        self.detach_from_parent(child);
        self.insert(child, ChildOf(parent));
        if let Some(children) = self.get_mut::<Children>(parent) {
            children.0.push(child);
        } else {
            self.insert(parent, Children(vec![child]));
        }
        Ok(())
    }

    /// 부모에서 떼어 루트로 만든다.
    pub fn remove_parent(&mut self, child: Entity) {
        self.detach_from_parent(child);
        self.remove::<ChildOf>(child);
    }

    /// 부모.
    #[must_use]
    pub fn parent(&self, entity: Entity) -> Option<Entity> {
        self.get::<ChildOf>(entity).map(|c| c.0)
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
                self.remove::<Children>(parent);
            }
        }
    }

    /// 삭제 직전 정리: 부모 목록에서 빠지고, 자식들은 루트가 된다.
    pub(crate) fn detach_before_despawn(&mut self, entity: Entity) {
        self.detach_from_parent(entity);
        let children = self.children(entity).to_vec();
        for child in children {
            self.remove::<ChildOf>(child);
        }
    }
}
