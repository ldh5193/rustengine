//! 엔티티와 자손을 함께 다루는 연산 만들기: 지우기, 복제.

use std::collections::HashSet;

use engine_scene::prefab;

use super::{EditOp, EditorDoc};

impl EditorDoc {
    /// 엔티티와 모든 자손을 지우는 연산 (자손부터). 프리팹 안 엔티티는 인스턴스와 함께 사라지므로 연산이 없다.
    #[must_use]
    pub fn remove_subtree(&self, key: &str) -> EditOp {
        let mut order = Vec::new();
        self.collect_subtree(key, &mut order);
        order.reverse();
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
                    let link = self.link(k)?;
                    let instance = renamed.iter().find(|(old, _)| *old == link.instance)?;
                    Some(prefab::world_key(&instance.1, &link.local))
                })
        };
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
