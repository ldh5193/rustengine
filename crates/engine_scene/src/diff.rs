//! 씬 문서 두 개의 의미 단위 비교.
//!
//! 텍스트 diff는 "몇 번째 줄이 바뀌었다"를 말하지만, 이것은 "엔티티 player의 Health.max가 100 → 120"을 말한다.

use std::fmt;

use crate::{SceneDoc, SceneEntityDoc};
use engine_reflect::{Value, ron};
use serde::Serialize;

/// 변경 하나.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct Change {
    /// `added` / `removed` / `changed`.
    pub op: &'static str,
    /// 엔티티 키.
    pub entity: String,
    /// 엔티티 안의 위치 (`Health.max`, `parent`). 엔티티 자체의 추가·삭제면 비어 있음.
    pub path: String,
    /// 이전 값 (RON).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    /// 이후 값 (RON).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
}

impl fmt::Display for Change {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mark = match self.op {
            "added" => '+',
            "removed" => '-',
            _ => '~',
        };
        if self.path.is_empty() {
            let what = if self.op == "added" {
                "엔티티 추가"
            } else {
                "엔티티 삭제"
            };
            return write!(f, "{mark} {}  ({what})", self.entity);
        }
        match (&self.before, &self.after) {
            (Some(b), Some(a)) => write!(f, "{mark} {}  {}: {b} → {a}", self.entity, self.path),
            (None, Some(a)) => write!(f, "{mark} {}  {}: {a}", self.entity, self.path),
            (Some(b), None) => write!(f, "{mark} {}  {}: {b}", self.entity, self.path),
            (None, None) => write!(f, "{mark} {}  {}", self.entity, self.path),
        }
    }
}

/// 값 트리를 (경로, 잎 값) 목록으로 편다. 구조체 필드는 `.이름`, 튜플 요소는 `.번호`.
fn flatten(value: &Value, prefix: &str, out: &mut Vec<(String, String)>) {
    let join = |segment: &str| {
        if prefix.is_empty() {
            segment.to_owned()
        } else {
            format!("{prefix}.{segment}")
        }
    };
    match value {
        Value::Struct(fields) if !fields.is_empty() => {
            for (name, v) in fields {
                flatten(v, &join(name), out);
            }
        }
        // 길이 1 튜플(Name("x"))은 안쪽 값 자체로 본다.
        Value::Tuple(items) if items.len() == 1 => flatten(&items[0], prefix, out),
        Value::Tuple(items) if !items.is_empty() => {
            for (i, v) in items.iter().enumerate() {
                flatten(v, &join(&i.to_string()), out);
            }
        }
        leaf => out.push((prefix.to_owned(), ron::to_string(leaf))),
    }
}

fn component_leaves(entity: &SceneEntityDoc, name: &str) -> Vec<(String, String)> {
    let mut leaves = Vec::new();
    if let Some((_, value)) = entity.components.iter().find(|(n, _)| n == name) {
        flatten(value, name, &mut leaves);
    }
    leaves
}

/// 프리팹 인스턴스 정보를 잎 목록으로: `prefab.source`, `prefab.removed.Speed`, `prefab.overrides.eye.Look.tint`.
fn prefab_leaves(entity: &SceneEntityDoc) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let Some(prefab) = &entity.prefab else {
        return out;
    };
    out.push((
        "prefab.source".to_owned(),
        ron::to_string(&Value::String(prefab.source.path.clone())),
    ));
    for name in &prefab.removed {
        out.push((format!("prefab.removed.{name}"), "(뺌)".to_owned()));
    }
    for (local, o) in &prefab.overrides {
        for (name, value) in &o.components {
            flatten(value, &format!("prefab.overrides.{local}.{name}"), &mut out);
        }
        for name in &o.removed {
            out.push((
                format!("prefab.overrides.{local}.removed.{name}"),
                "(뺌)".to_owned(),
            ));
        }
    }
    out
}

fn compare_leaves(
    changes: &mut Vec<Change>,
    key: &str,
    la: &[(String, String)],
    lb: &[(String, String)],
) {
    for (path, value) in lb {
        match la.iter().find(|(p, _)| p == path) {
            Some((_, old)) if old != value => {
                changes.push(change("changed", key, path, Some(old), Some(value)));
            }
            Some(_) => {}
            None => changes.push(change("added", key, path, None, Some(value))),
        }
    }
    for (path, old) in la {
        if !lb.iter().any(|(p, _)| p == path) {
            changes.push(change("removed", key, path, Some(old), None));
        }
    }
}

fn change(
    op: &'static str,
    entity: &str,
    path: &str,
    before: Option<&str>,
    after: Option<&str>,
) -> Change {
    Change {
        op,
        entity: entity.to_owned(),
        path: path.to_owned(),
        before: before.map(str::to_owned),
        after: after.map(str::to_owned),
    }
}

/// 두 씬의 차이. 순서: 이후 씬의 엔티티 순서, 삭제된 엔티티는 그 뒤.
#[must_use]
pub fn diff(before: &SceneDoc, after: &SceneDoc) -> Vec<Change> {
    let mut changes = Vec::new();
    for b in &after.entities {
        let Some(a) = before.entity(&b.key) else {
            changes.push(change("added", &b.key, "", None, None));
            continue;
        };
        if a.parent != b.parent {
            changes.push(change(
                "changed",
                &b.key,
                "parent",
                Some(a.parent.as_deref().unwrap_or("(없음)")),
                Some(b.parent.as_deref().unwrap_or("(없음)")),
            ));
        }
        let mut names: Vec<&str> = a
            .components
            .iter()
            .chain(&b.components)
            .map(|(n, _)| n.as_str())
            .collect();
        names.sort_unstable();
        names.dedup();
        for name in names {
            let has_a = a.components.iter().any(|(n, _)| n == name);
            let has_b = b.components.iter().any(|(n, _)| n == name);
            match (has_a, has_b) {
                (true, false) => changes.push(change("removed", &b.key, name, None, None)),
                (false, true) => changes.push(change("added", &b.key, name, None, None)),
                _ => {
                    let (la, lb) = (component_leaves(a, name), component_leaves(b, name));
                    compare_leaves(&mut changes, &b.key, &la, &lb);
                }
            }
        }
        compare_leaves(&mut changes, &b.key, &prefab_leaves(a), &prefab_leaves(b));
    }
    for a in &before.entities {
        if after.entity(&a.key).is_none() {
            changes.push(change("removed", &a.key, "", None, None));
        }
    }
    changes
}
