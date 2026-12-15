//! 편집 연산 적용: 연산마다 문서를 고치고 역연산을 만든다.

use engine_reflect::Value;
use engine_scene::SceneEntityDoc;
use engine_scene::prefab::PrefabOverride;

use super::{EditError, EditOp, EditorDoc, error};

impl EditorDoc {
    /// 연산을 적용하고 역연산을 돌려준다. 실패하면 문서는 그대로다.
    ///
    /// # Errors
    /// 없는 엔티티, 겹치는 키, 순환 부모 등.
    pub fn apply(&mut self, op: EditOp) -> Result<EditOp, EditError> {
        let before = self.scene.clone();
        match self.apply_inner(op) {
            Ok(inverse) => {
                self.revision += 1;
                self.rebuild_view();
                Ok(inverse)
            }
            Err(e) => {
                self.scene = before;
                Err(e)
            }
        }
    }

    /// 연산 하나를 종류에 맞게 적용한다 (실패해도 문서를 되돌리지 않는다).
    fn apply_inner(&mut self, op: EditOp) -> Result<EditOp, EditError> {
        match op {
            EditOp::SetComponent { key, name, value } => self.set_component(key, name, value),
            EditOp::InsertEntity { index, entity } => self.insert_entity(index, entity),
            EditOp::RemoveEntity { key } => self.remove_entity(key),
            EditOp::SetParent { key, parent } => self.set_parent(key, parent),
            EditOp::SetPrefabOverride {
                instance,
                local,
                name,
                value,
                removed,
            } => self.set_override(instance, local, name, value, removed),
            EditOp::ReplaceEntity { entity } => self.replace_entity(entity),
            EditOp::RenameEntity { key, to } => self.rename_entity(key, to),
            EditOp::Batch(ops) => self.apply_batch(ops),
        }
    }

    /// [`EditOp::SetComponent`] 적용: 컴포넌트를 넣거나 바꾸거나 뺀다.
    fn set_component(
        &mut self,
        key: String,
        name: String,
        value: Option<Value>,
    ) -> Result<EditOp, EditError> {
        let entity = self
            .scene
            .entities
            .iter_mut()
            .find(|e| e.key == key)
            .ok_or_else(|| error(format!("엔티티 `{key}`가 없습니다")))?;
        let slot = entity.components.iter().position(|(n, _)| *n == name);
        let previous = match (slot, value) {
            (Some(i), Some(v)) => Some(std::mem::replace(&mut entity.components[i].1, v)),
            (Some(i), None) => Some(entity.components.remove(i).1),
            (None, Some(v)) => {
                entity.components.push((name.clone(), v));
                entity.components.sort_by(|a, b| a.0.cmp(&b.0));
                None
            }
            (None, None) => None,
        };
        Ok(EditOp::SetComponent {
            key,
            name,
            value: previous,
        })
    }

    /// [`EditOp::InsertEntity`] 적용: 키와 부모를 확인하고 넣는다.
    fn insert_entity(&mut self, index: usize, entity: SceneEntityDoc) -> Result<EditOp, EditError> {
        if self.raw_entity(&entity.key).is_some() {
            return Err(error(format!("키 `{}`가 이미 있습니다", entity.key)));
        }
        if let Some(parent) = &entity.parent
            && !self.parent_exists(parent)
        {
            return Err(error(format!("부모 `{parent}`가 없습니다")));
        }
        let key = entity.key.clone();
        let index = index.min(self.scene.entities.len());
        self.scene.entities.insert(index, entity);
        Ok(EditOp::RemoveEntity { key })
    }

    /// [`EditOp::RemoveEntity`] 적용: 자식(프리팹 안 엔티티의 자식 포함)이 없을 때만 뺀다.
    fn remove_entity(&mut self, key: String) -> Result<EditOp, EditError> {
        let index = self
            .index_of(&key)
            .ok_or_else(|| error(format!("엔티티 `{key}`가 없습니다")))?;
        let parts: Vec<&str> = self
            .view
            .doc
            .entities
            .iter()
            .zip(&self.view.links)
            .filter(|(_, l)| l.as_ref().is_some_and(|l| l.instance == key))
            .map(|(e, _)| e.key.as_str())
            .collect();
        if self.scene.entities.iter().any(|e| {
            e.parent
                .as_deref()
                .is_some_and(|p| p == key || parts.contains(&p))
        }) {
            return Err(error(format!(
                "`{key}`에 자식이 있습니다 (remove_subtree로 함께 지움)"
            )));
        }
        let entity = self.scene.entities.remove(index);
        Ok(EditOp::InsertEntity { index, entity })
    }

    /// [`EditOp::SetParent`] 적용: 부모가 있고 순환하지 않을 때만 바꾼다.
    fn set_parent(&mut self, key: String, parent: Option<String>) -> Result<EditOp, EditError> {
        if let Some(p) = &parent {
            if !self.parent_exists(p) {
                return Err(error(format!("부모 `{p}`가 없습니다")));
            }
            if self.is_ancestor(&key, p) {
                return Err(error(format!(
                    "`{p}`는 `{key}`의 자손이라 부모가 될 수 없습니다"
                )));
            }
        }
        let entity = self
            .scene
            .entities
            .iter_mut()
            .find(|e| e.key == key)
            .ok_or_else(|| error(format!("엔티티 `{key}`가 없습니다")))?;
        let previous = std::mem::replace(&mut entity.parent, parent);
        Ok(EditOp::SetParent {
            key,
            parent: previous,
        })
    }

    /// [`EditOp::ReplaceEntity`] 적용: 같은 키의 엔티티를 통째로 바꾼다.
    fn replace_entity(&mut self, entity: SceneEntityDoc) -> Result<EditOp, EditError> {
        let slot = self
            .scene
            .entities
            .iter_mut()
            .find(|e| e.key == entity.key)
            .ok_or_else(|| error(format!("엔티티 `{}`가 없습니다", entity.key)))?;
        let previous = std::mem::replace(slot, entity);
        Ok(EditOp::ReplaceEntity { entity: previous })
    }

    /// [`EditOp::RenameEntity`] 적용: 키를 바꾸고 자식(프리팹 안 엔티티의 자식 포함)의 부모 키를 맞춘다.
    fn rename_entity(&mut self, key: String, to: String) -> Result<EditOp, EditError> {
        if to.is_empty() || to.contains(char::is_whitespace) {
            return Err(error(format!("키로 쓸 수 없습니다: `{to}`")));
        }
        if self.entity(&to).is_some() {
            return Err(error(format!("키 `{to}`가 이미 있습니다")));
        }
        let index = self
            .index_of(&key)
            .ok_or_else(|| error(format!("엔티티 `{key}`가 없습니다")))?;
        let moved: Vec<(usize, String)> = self
            .scene
            .entities
            .iter()
            .enumerate()
            .filter_map(|(i, e)| {
                let parent = e.parent.as_deref()?;
                if parent == key {
                    return Some((i, to.clone()));
                }
                let link = self.link(parent).filter(|l| l.instance == key)?;
                Some((i, engine_scene::prefab::world_key(&to, &link.local)))
            })
            .collect();
        for (i, parent) in moved {
            self.scene.entities[i].parent = Some(parent);
        }
        self.scene.entities[index].key.clone_from(&to);
        Ok(EditOp::RenameEntity { key: to, to: key })
    }

    /// [`EditOp::Batch`] 적용: 차례로 적용하고 역연산은 거꾸로 묶는다.
    fn apply_batch(&mut self, ops: Vec<EditOp>) -> Result<EditOp, EditError> {
        let mut inverses = Vec::with_capacity(ops.len());
        for op in ops {
            inverses.push(self.apply_inner(op)?);
        }
        inverses.reverse();
        Ok(EditOp::Batch(inverses))
    }

    /// [`EditOp::SetPrefabOverride`] 적용: 루트는 인스턴스의 `components`·`removed`, 안쪽은 `overrides`의 칸.
    fn set_override(
        &mut self,
        instance: String,
        local: String,
        name: String,
        value: Option<Value>,
        removed: bool,
    ) -> Result<EditOp, EditError> {
        let entity = self
            .scene
            .entities
            .iter_mut()
            .find(|e| e.key == instance)
            .ok_or_else(|| error(format!("인스턴스 `{instance}`가 없습니다")))?;
        let prefab = entity
            .prefab
            .as_mut()
            .ok_or_else(|| error(format!("`{instance}`는 프리팹 인스턴스가 아닙니다")))?;
        let (previous, was_removed) = if local.is_empty() {
            let previous = set_slot(&mut entity.components, &name, value);
            (previous, set_flag(&mut prefab.removed, &name, removed))
        } else {
            let slot = if let Some(i) = prefab.overrides.iter().position(|(k, _)| *k == local) {
                i
            } else {
                prefab
                    .overrides
                    .push((local.clone(), PrefabOverride::default()));
                prefab.overrides.len() - 1
            };
            let o = &mut prefab.overrides[slot].1;
            let previous = set_slot(&mut o.components, &name, value);
            let was = set_flag(&mut o.removed, &name, removed);
            if o.is_empty() {
                prefab.overrides.remove(slot);
            }
            (previous, was)
        };
        Ok(EditOp::SetPrefabOverride {
            instance,
            local,
            name,
            value: previous,
            removed: was_removed,
        })
    }
}

/// 이름순 슬롯에 값을 넣거나(`Some`) 뺀다(`None`). 이전 값.
fn set_slot(slots: &mut Vec<(String, Value)>, name: &str, value: Option<Value>) -> Option<Value> {
    let index = slots.iter().position(|(n, _)| n == name);
    match (index, value) {
        (Some(i), Some(v)) => Some(std::mem::replace(&mut slots[i].1, v)),
        (Some(i), None) => Some(slots.remove(i).1),
        (None, Some(v)) => {
            slots.push((name.to_owned(), v));
            slots.sort_by(|a, b| a.0.cmp(&b.0));
            None
        }
        (None, None) => None,
    }
}

/// 이름 목록에 넣거나 뺀다. 이전에 있었는지.
fn set_flag(list: &mut Vec<String>, name: &str, on: bool) -> bool {
    let was = list.iter().any(|n| n == name);
    if on && !was {
        list.push(name.to_owned());
    } else if !on && was {
        list.retain(|n| n != name);
    }
    was
}
