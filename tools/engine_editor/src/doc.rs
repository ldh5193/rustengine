//! 편집 중인 씬 문서와 편집 연산, Undo/Redo.
//!
//! 규칙: 문서는 **편집 연산([`EditOp`])으로만** 바뀐다. 연산을 적용하면 역연산을 돌려주고, 그것을 Undo 스택에 쌓는다.
//! UE의 `FScopedTransaction` + `Modify()`와 같은 자리지만, 객체 상태를 통째로 찍는 대신 연산 단위로 되돌린다.
//!
//! 문서 안 컴포넌트 값은 **파일에 적힌 모양 그대로**(기본값과 같은 필드는 빠진 모양)다. 그래야 건드리지 않은
//! 컴포넌트는 저장할 때 바이트 단위로 같다.
//!
//! 프리팹(M15): `scene`은 파일 그대로(인스턴스 = `prefab: ..`)이고, `view`는 인스턴스를 펼친 모양이다.
//! 읽기(`entity`·`component`·`children`)는 `view`를 보고, 프리팹 안 엔티티를 고치는 편집은
//! [`EditOp::SetPrefabOverride`]로 인스턴스의 덮어쓰기를 바꾼다 (UE에서 배치한 블루프린트의 값만 바꾸는 것).
//!
//! ```text
//! scene (파일 그대로) ──expand(prefab_texts)──► view (펼친 모양 + 링크)  ← 계층·인스펙터·미리 보기가 읽음
//!   ▲ EditOp                                         │ 프리팹 안 엔티티 편집
//!   └──────────── SetPrefabOverride (instance, local, 컴포넌트) ◄┘
//! ```

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

use engine_reflect::Value;
use engine_scene::prefab::{self, Expanded, PrefabLink, PrefabOverride};
use engine_scene::{SceneDoc, SceneEntityDoc};

/// 편집 연산 하나. 적용하면 역연산이 나온다.
#[derive(Debug, Clone, PartialEq)]
pub enum EditOp {
    /// 컴포넌트를 넣거나 바꾸거나(`Some`) 뺀다(`None`).
    SetComponent {
        /// 엔티티 키.
        key: String,
        /// 컴포넌트 이름.
        name: String,
        /// 새 값 (파일 모양). `None`이면 제거.
        value: Option<Value>,
    },
    /// 엔티티를 `index` 자리에 넣는다.
    InsertEntity {
        /// 문서 속 순서.
        index: usize,
        /// 엔티티.
        entity: SceneEntityDoc,
    },
    /// 엔티티 하나를 뺀다 (자식은 그대로 — 자식까지 지우려면 [`remove_subtree`]).
    RemoveEntity {
        /// 엔티티 키.
        key: String,
    },
    /// 부모를 바꾼다.
    SetParent {
        /// 엔티티 키.
        key: String,
        /// 새 부모 키 (`None` = 최상위).
        parent: Option<String>,
    },
    /// 프리팹 인스턴스 안 엔티티의 컴포넌트 덮어쓰기를 바꾼다 (루트는 `local`이 빈 문자열).
    SetPrefabOverride {
        /// 인스턴스 엔티티 키.
        instance: String,
        /// 인스턴스 안 로컬 키.
        local: String,
        /// 컴포넌트 이름.
        name: String,
        /// 덮어쓸 부분 값 (`None` = 덮어쓰지 않음, 프리팹 값 그대로).
        value: Option<Value>,
        /// 이 컴포넌트를 뺐는지.
        removed: bool,
    },
    /// 엔티티 하나를 통째로 바꾼다 (키는 같아야 함). 프리팹 풀기에 쓴다.
    ReplaceEntity {
        /// 새 내용.
        entity: SceneEntityDoc,
    },
    /// 여러 연산을 하나로 (Undo 한 번에 모두 되돌아감).
    Batch(Vec<EditOp>),
}

/// 편집 실패.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditError(pub String);

impl std::fmt::Display for EditError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for EditError {}

fn error(message: impl Into<String>) -> EditError {
    EditError(message.into())
}

/// 편집 중인 문서.
#[derive(Debug, Clone, Default)]
pub struct EditorDoc {
    /// 씬 내용.
    pub scene: SceneDoc,
    /// 파일 경로 (새 문서면 `None`).
    pub path: Option<PathBuf>,
    /// 바뀔 때마다 1씩 오른다 (미리 보기 동기화·저장 표시용).
    pub revision: u64,
    /// 마지막으로 저장(또는 연) 때의 `revision`.
    pub saved_revision: u64,
    /// 마지막으로 읽거나 쓴 파일 텍스트와 그 문서 — 저장할 때 바꾸지 않은 엔티티의 원본 줄을 지킨다.
    pub source: Option<(String, SceneDoc)>,
    /// 프리팹을 펼친 모양 (`revision`마다 다시 만든다).
    pub view: Expanded,
    /// `view`를 만든 `revision`.
    pub view_revision: Option<u64>,
    /// 펼치기 실패 이유 (없는 프리팹 등). 실패하면 `view`는 인스턴스를 펼치지 않은 문서.
    pub view_error: Option<String>,
    /// 읽어 둔 프리팹 파일 텍스트 (에셋 폴더 기준 경로 → 텍스트). 펼치기는 파일을 다시 읽지 않는다.
    pub prefab_texts: BTreeMap<String, String>,
    /// 프리팹 UID → 경로.
    pub prefab_uids: BTreeMap<String, String>,
}

impl EditorDoc {
    /// 저장할 텍스트: 바꾸지 않은 엔티티는 원본 줄 그대로 (`text::render_preserving`).
    #[must_use]
    pub fn to_text(&self) -> String {
        match &self.source {
            Some((text, before)) => crate::text::render_preserving(text, before, &self.scene),
            None => self.scene.to_ron(),
        }
    }

    /// 저장 뒤 바뀌었는지.
    #[must_use]
    pub fn dirty(&self) -> bool {
        match &self.source {
            // 마지막으로 읽거나 쓴 내용과 비교 (Undo로 되돌리면 깨끗해진다)
            Some((_, saved)) => *saved != self.scene,
            None => self.revision != self.saved_revision,
        }
    }

    /// 키로 엔티티 순서를 찾는다 (파일 문서).
    #[must_use]
    pub fn index_of(&self, key: &str) -> Option<usize> {
        self.scene.entities.iter().position(|e| e.key == key)
    }

    /// 화면에 보이는 문서: 프리팹을 펼친 `view` (아직 만들지 않았으면 파일 문서).
    #[must_use]
    pub fn shown(&self) -> &SceneDoc {
        if self.view_revision == Some(self.revision) {
            &self.view.doc
        } else {
            &self.scene
        }
    }

    /// 키로 엔티티를 찾는다 (펼친 모양 — 프리팹 안 엔티티 포함, 값은 덮어쓰기 반영).
    #[must_use]
    pub fn entity(&self, key: &str) -> Option<&SceneEntityDoc> {
        self.shown().entity(key)
    }

    /// 파일 문서의 엔티티 (프리팹 안 엔티티는 없다).
    #[must_use]
    pub fn raw_entity(&self, key: &str) -> Option<&SceneEntityDoc> {
        self.scene.entity(key)
    }

    /// 프리팹에서 온 엔티티면 링크 (인스턴스 루트 포함).
    #[must_use]
    pub fn link(&self, key: &str) -> Option<&PrefabLink> {
        if self.view_revision != Some(self.revision) {
            return None;
        }
        self.view.link(key)
    }

    /// 프리팹 안 엔티티(루트 아님)인지 — 지우기·옮기기를 할 수 없다.
    #[must_use]
    pub fn is_part(&self, key: &str) -> bool {
        self.link(key).is_some_and(|l| !l.local.is_empty())
    }

    /// 컴포넌트가 프리팹 값과 다른지 (덮어썼거나 뺐는지). 프리팹에서 오지 않은 엔티티면 `false`.
    #[must_use]
    pub fn is_overridden(&self, key: &str, name: &str) -> bool {
        let Some(link) = self.link(key) else {
            return false;
        };
        let Some(prefab) = self
            .raw_entity(&link.instance)
            .and_then(|e| e.prefab.as_ref())
        else {
            return false;
        };
        if link.local.is_empty() {
            prefab.removed.iter().any(|n| n == name)
                || self
                    .raw_entity(&link.instance)
                    .is_some_and(|e| e.components.iter().any(|(n, _)| n == name))
        } else {
            prefab.override_of(&link.local).is_some_and(|o| {
                o.removed.iter().any(|n| n == name) || o.components.iter().any(|(n, _)| n == name)
            })
        }
    }

    /// 프리팹 안 엔티티에서 뺀 컴포넌트 이름.
    #[must_use]
    pub fn removed_components(&self, key: &str) -> Vec<String> {
        let Some(link) = self.link(key) else {
            return Vec::new();
        };
        let Some(prefab) = self
            .raw_entity(&link.instance)
            .and_then(|e| e.prefab.as_ref())
        else {
            return Vec::new();
        };
        if link.local.is_empty() {
            prefab.removed.clone()
        } else {
            prefab
                .override_of(&link.local)
                .map_or_default(|o| o.removed.clone())
        }
    }

    /// 부모로 둘 수 있는 키인지: 파일 문서의 엔티티, 펼친 엔티티, 또는 (묶음 연산 도중 아직 펼치지 않은)
    /// 문서 속 인스턴스의 안쪽 키(`인스턴스/…`).
    fn parent_exists(&self, key: &str) -> bool {
        self.raw_entity(key).is_some()
            || self.entity(key).is_some()
            || self.scene.entities.iter().any(|e| {
                e.prefab.is_some()
                    && key
                        .strip_prefix(e.key.as_str())
                        .is_some_and(|rest| rest.starts_with('/'))
            })
    }

    /// 파일 문서를 다시 펼친다 (읽어 둔 `prefab_texts`로, 파일은 읽지 않음). 편집·Undo마다 자동으로 부른다.
    pub fn rebuild_view(&mut self) {
        let texts = &self.prefab_texts;
        let uids = &self.prefab_uids;
        let result = prefab::expand(&self.scene, &mut |source| {
            let path = source
                .uid
                .as_ref()
                .and_then(|u| uids.get(u))
                .map_or(source.path.as_str(), String::as_str);
            texts
                .get(path)
                .cloned()
                .ok_or_else(|| "에디터가 아직 읽지 않은 프리팹".to_owned())
        });
        match result {
            Ok(view) => {
                self.view = view;
                self.view_error = None;
            }
            Err(e) => {
                let mut doc = self.scene.clone();
                for entity in &mut doc.entities {
                    entity.prefab = None;
                }
                self.view = Expanded {
                    links: vec![None; doc.entities.len()],
                    doc,
                    instances: Vec::new(),
                };
                self.view_error = Some(e.to_string());
            }
        }
        self.view_revision = Some(self.revision);
    }

    /// 컴포넌트 값 (파일 모양).
    #[must_use]
    pub fn component(&self, key: &str, name: &str) -> Option<&Value> {
        self.entity(key)?
            .components
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v)
    }

    /// 직계 자식 키 (펼친 문서 순서).
    #[must_use]
    pub fn children(&self, key: &str) -> Vec<String> {
        self.shown()
            .entities
            .iter()
            .filter(|e| e.parent.as_deref() == Some(key))
            .map(|e| e.key.clone())
            .collect()
    }

    /// `ancestor`가 `key`의 조상(또는 자기 자신)인지.
    #[must_use]
    pub fn is_ancestor(&self, ancestor: &str, key: &str) -> bool {
        let mut cursor = Some(key.to_owned());
        let mut steps = 0;
        while let Some(current) = cursor {
            if current == ancestor {
                return true;
            }
            steps += 1;
            if steps > self.shown().entities.len() {
                return false; // 문서가 순환을 갖고 있음 (직접 고친 파일)
            }
            cursor = self.entity(&current).and_then(|e| e.parent.clone());
        }
        false
    }

    /// 쓰이지 않은 키를 만든다: `base`, `base_2`, `base_3`, ...
    #[must_use]
    pub fn unique_key(&self, base: &str) -> String {
        let base = if base.is_empty() { "entity" } else { base };
        let free = |k: &str| self.entity(k).is_none() && self.raw_entity(k).is_none();
        if free(base) {
            return base.to_owned();
        }
        (2..100_000)
            .map(|n| format!("{base}_{n}"))
            .find(|k| free(k))
            .unwrap_or_else(|| base.to_owned())
    }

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

    #[expect(
        clippy::too_many_lines,
        reason = "연산 종류별 적용과 검증 (역연산을 같은 자리에서 만든다)"
    )]
    fn apply_inner(&mut self, op: EditOp) -> Result<EditOp, EditError> {
        match op {
            EditOp::SetComponent { key, name, value } => {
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
            EditOp::InsertEntity { index, entity } => {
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
            EditOp::RemoveEntity { key } => {
                let index = self
                    .index_of(&key)
                    .ok_or_else(|| error(format!("엔티티 `{key}`가 없습니다")))?;
                // 이 엔티티(또는 이 인스턴스의 프리팹 안 엔티티)를 부모로 둔 엔티티가 있으면 안 된다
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
            EditOp::SetParent { key, parent } => {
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
            EditOp::SetPrefabOverride {
                instance,
                local,
                name,
                value,
                removed,
            } => self.set_override(instance, local, name, value, removed),
            EditOp::ReplaceEntity { entity } => {
                let slot = self
                    .scene
                    .entities
                    .iter_mut()
                    .find(|e| e.key == entity.key)
                    .ok_or_else(|| error(format!("엔티티 `{}`가 없습니다", entity.key)))?;
                let previous = std::mem::replace(slot, entity);
                Ok(EditOp::ReplaceEntity { entity: previous })
            }
            EditOp::Batch(ops) => {
                let mut inverses = Vec::with_capacity(ops.len());
                for op in ops {
                    inverses.push(self.apply_inner(op)?);
                }
                inverses.reverse();
                Ok(EditOp::Batch(inverses))
            }
        }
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

    /// 엔티티와 모든 자손을 지우는 연산 (자손부터). 프리팹 안 엔티티는 인스턴스와 함께 사라지므로 연산이 없다.
    #[must_use]
    pub fn remove_subtree(&self, key: &str) -> EditOp {
        let mut order = Vec::new();
        self.collect_subtree(key, &mut order);
        order.reverse(); // 자손이 먼저
        EditOp::Batch(
            order
                .into_iter()
                .filter(|k| self.raw_entity(k).is_some())
                .map(|key| EditOp::RemoveEntity { key })
                .collect(),
        )
    }

    fn collect_subtree(&self, key: &str, out: &mut Vec<String>) {
        if out.iter().any(|k| k == key) || self.entity(key).is_none() {
            return;
        }
        out.push(key.to_owned());
        for child in self.children(key) {
            self.collect_subtree(&child, out);
        }
    }

    /// 엔티티(자손 포함)를 복제하는 연산. 새 키는 겹치지 않게 만든다. (연산, 복제된 루트 키)
    #[must_use]
    pub fn duplicate_subtree(&self, key: &str) -> Option<(EditOp, String)> {
        let mut order = Vec::new();
        self.collect_subtree(key, &mut order);
        if order.is_empty() {
            return None;
        }
        let mut taken: HashSet<String> =
            self.scene.entities.iter().map(|e| e.key.clone()).collect();
        let mut renamed = Vec::new();
        for old in order.iter().filter(|k| self.raw_entity(k).is_some()) {
            let mut candidate = (2..100_000)
                .map(|n| format!("{old}_{n}"))
                .find(|k| !taken.contains(k))
                .unwrap_or_else(|| format!("{old}_copy"));
            if !taken.insert(candidate.clone()) {
                candidate.push_str("_copy");
                taken.insert(candidate.clone());
            }
            renamed.push((old.clone(), candidate));
        }
        let rename = |k: &str| {
            renamed
                .iter()
                .find(|(old, _)| old == k)
                .map(|(_, new)| new.clone())
                .or_else(|| {
                    // 프리팹 안 엔티티: 복제한 인스턴스 안의 같은 자리
                    let link = self.link(k)?;
                    let instance = renamed.iter().find(|(old, _)| *old == link.instance)?;
                    Some(prefab::world_key(&instance.1, &link.local))
                })
        };
        // 원본 서브트리 바로 뒤에 넣는다.
        let mut index = order
            .iter()
            .filter_map(|k| self.index_of(k))
            .max()
            .map_or(self.scene.entities.len(), |i| i + 1);
        let mut ops = Vec::new();
        for old in &order {
            let Some(source) = self.raw_entity(old) else {
                continue;
            };
            let mut copy = source.clone();
            copy.key = rename(old).unwrap_or_else(|| old.clone());
            copy.parent = source
                .parent
                .as_deref()
                .map(|p| rename(p).unwrap_or_else(|| p.to_owned()));
            ops.push(EditOp::InsertEntity {
                index,
                entity: copy,
            });
            index += 1;
        }
        let root = rename(key)?;
        Some((EditOp::Batch(ops), root))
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

/// Undo/Redo 스택.
#[derive(Debug, Default)]
pub struct History {
    undo: Vec<(String, EditOp)>,
    redo: Vec<(String, EditOp)>,
    /// 진행 중인 손동작(드래그·타이핑)의 묶음 키. 같은 키의 편집은 Undo 한 번으로 합친다.
    open: Option<String>,
}

impl History {
    /// 연속 편집(드래그 중 매 프레임, 타이핑 한 글자씩)을 하나로 합쳐 적용한다. 같은 `gesture` 키가
    /// [`History::end_gesture`] 전까지 이어지면, Undo는 손동작 전 상태로 한 번에 돌아간다.
    ///
    /// # Errors
    /// 연산이 실패하면 문서와 스택은 그대로다.
    pub fn apply_gesture(
        &mut self,
        doc: &mut EditorDoc,
        label: impl Into<String>,
        gesture: &str,
        op: EditOp,
    ) -> Result<(), EditError> {
        if self.open.as_deref() == Some(gesture) && !self.undo.is_empty() {
            doc.apply(op)?; // 역연산은 버린다: 첫 편집의 역연산이 손동작 전 상태로 되돌린다
            self.redo.clear();
            return Ok(());
        }
        self.apply(doc, label, op)?;
        self.open = Some(gesture.to_owned());
        Ok(())
    }

    /// 진행 중인 손동작을 끝낸다 (마우스를 놓음, 입력 칸을 벗어남).
    pub fn end_gesture(&mut self) {
        self.open = None;
    }

    /// 연산을 적용하고 Undo 스택에 쌓는다. Redo 스택은 비운다.
    ///
    /// # Errors
    /// 연산이 실패하면 문서와 스택은 그대로다.
    pub fn apply(
        &mut self,
        doc: &mut EditorDoc,
        label: impl Into<String>,
        op: EditOp,
    ) -> Result<(), EditError> {
        let inverse = doc.apply(op)?;
        self.undo.push((label.into(), inverse));
        self.redo.clear();
        self.open = None;
        Ok(())
    }

    /// 마지막 편집을 되돌린다. 되돌린 편집의 이름.
    pub fn undo(&mut self, doc: &mut EditorDoc) -> Option<String> {
        self.open = None;
        let (label, op) = self.undo.pop()?;
        match doc.apply(op) {
            Ok(inverse) => {
                self.redo.push((label.clone(), inverse));
                Some(label)
            }
            Err(e) => {
                tracing::warn!(%e, "Undo 실패 (문서가 밖에서 바뀜?)");
                None
            }
        }
    }

    /// 되돌린 편집을 다시 한다.
    pub fn redo(&mut self, doc: &mut EditorDoc) -> Option<String> {
        self.open = None;
        let (label, op) = self.redo.pop()?;
        match doc.apply(op) {
            Ok(inverse) => {
                self.undo.push((label.clone(), inverse));
                Some(label)
            }
            Err(e) => {
                tracing::warn!(%e, "Redo 실패");
                None
            }
        }
    }

    /// 스택을 비운다 (다른 파일을 열 때).
    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.open = None;
    }

    /// (Undo 가능한 편집 이름들, Redo 가능한 편집 이름들) — 최근 것이 끝.
    #[must_use]
    pub fn labels(&self) -> (Vec<&str>, Vec<&str>) {
        (
            self.undo.iter().map(|(l, _)| l.as_str()).collect(),
            self.redo.iter().map(|(l, _)| l.as_str()).collect(),
        )
    }
}
