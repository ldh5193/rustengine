//! 그래프 두 개의 의미 단위 비교 (`graph diff`).
//!
//! 텍스트 diff는 "12번째 줄이 바뀌었다"를 말하지만, 이것은 "노드 chase의 speed: 120 → 140",
//! "엣지 sel.1 → flee.in 추가"를 말한다. 카탈로그를 주면 적지 않은 매개변수를 기본값으로 채운 뒤 비교해
//! "기본값을 적었다 / 지웠다"는 차이로 치지 않는다. 노드 위치(레이아웃)는 비교하지 않는다.

use std::collections::BTreeSet;
use std::fmt;

use engine_reflect::{Value, ron};
use serde::Serialize;

use crate::catalog::Catalog;
use crate::doc::{Edge, GraphDoc, NodeDoc};

/// 변경 하나.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Change {
    /// `added` / `removed` / `changed`.
    pub op: &'static str,
    /// 위치: `nodes.chase`, `nodes.chase.params.speed`, `edges`, `variables.target`, `domain`.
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
        match (&self.before, &self.after) {
            (Some(b), Some(a)) => write!(f, "{mark} {}: {b} → {a}", self.path),
            (None, Some(v)) | (Some(v), None) => write!(f, "{mark} {}  {v}", self.path),
            (None, None) => write!(f, "{mark} {}", self.path),
        }
    }
}

fn change(op: &'static str, path: String, before: Option<String>, after: Option<String>) -> Change {
    Change {
        op,
        path,
        before,
        after,
    }
}

/// 카탈로그 기본값으로 빠진 매개변수를 채운 노드 (모르는 종류면 그대로).
fn filled(node: &NodeDoc, domain: &str, catalog: Option<&Catalog>) -> NodeDoc {
    let mut node = node.clone();
    let Some(spec) = catalog
        .and_then(|c| c.domain(domain))
        .and_then(|d| d.node(&node.kind))
    else {
        return node;
    };
    for param in &spec.params {
        if node.param(&param.name).is_none()
            && let Ok(value) = ron::from_str(&param.default)
        {
            node.params.push((param.name.clone(), value));
        }
    }
    node
}

fn text(value: &Value) -> String {
    ron::to_string(value)
}

/// `before` → `after` 변경 목록 (위치순).
#[must_use]
pub fn diff(before: &GraphDoc, after: &GraphDoc, catalog: Option<&Catalog>) -> Vec<Change> {
    let mut out = Vec::new();
    if before.domain != after.domain {
        out.push(change(
            "changed",
            "domain".to_owned(),
            Some(before.domain.clone()),
            Some(after.domain.clone()),
        ));
    }
    if before.version != after.version {
        out.push(change(
            "changed",
            "version".to_owned(),
            Some(before.version.to_string()),
            Some(after.version.to_string()),
        ));
    }
    let names: BTreeSet<&String> = before
        .variables
        .keys()
        .chain(after.variables.keys())
        .collect();
    for name in names {
        let path = format!("variables.{name}");
        match (before.variables.get(name), after.variables.get(name)) {
            (Some(a), Some(b)) if a != b => {
                out.push(change("changed", path, Some(a.clone()), Some(b.clone())));
            }
            (Some(a), None) => out.push(change("removed", path, Some(a.clone()), None)),
            (None, Some(b)) => out.push(change("added", path, None, Some(b.clone()))),
            _ => {}
        }
    }
    let ids: BTreeSet<&String> = before.nodes.keys().chain(after.nodes.keys()).collect();
    for id in ids {
        let path = format!("nodes.{id}");
        match (before.nodes.get(id), after.nodes.get(id)) {
            (Some(a), None) => out.push(change("removed", path, Some(a.kind.clone()), None)),
            (None, Some(b)) => out.push(change("added", path, None, Some(b.kind.clone()))),
            (Some(a), Some(b)) => node_changes(
                &path,
                &filled(a, &before.domain, catalog),
                &filled(b, &after.domain, catalog),
                &mut out,
            ),
            (None, None) => {}
        }
    }
    let old: BTreeSet<&Edge> = before.edges.iter().collect();
    let new: BTreeSet<&Edge> = after.edges.iter().collect();
    for edge in old.difference(&new) {
        out.push(change(
            "removed",
            "edges".to_owned(),
            Some(edge.to_string()),
            None,
        ));
    }
    for edge in new.difference(&old) {
        out.push(change(
            "added",
            "edges".to_owned(),
            None,
            Some(edge.to_string()),
        ));
    }
    out
}

fn node_changes(path: &str, a: &NodeDoc, b: &NodeDoc, out: &mut Vec<Change>) {
    if a.kind != b.kind {
        out.push(change(
            "changed",
            format!("{path}.kind"),
            Some(a.kind.clone()),
            Some(b.kind.clone()),
        ));
    }
    let names: BTreeSet<&String> = a.params.iter().chain(&b.params).map(|(k, _)| k).collect();
    for name in names {
        let at = format!("{path}.params.{name}");
        match (a.param(name), b.param(name)) {
            (Some(x), Some(y)) if !same(x, y) => {
                out.push(change("changed", at, Some(text(x)), Some(text(y))));
            }
            (Some(x), None) => out.push(change("removed", at, Some(text(x)), None)),
            (None, Some(y)) => out.push(change("added", at, None, Some(text(y)))),
            _ => {}
        }
    }
    if a.comment != b.comment {
        out.push(change(
            "changed",
            format!("{path}.comment"),
            Some(text(&Value::String(a.comment.clone()))),
            Some(text(&Value::String(b.comment.clone()))),
        ));
    }
}

/// 같은 값인지 (정수 `2`와 실수 `2.0`, `"x"`와 `("x")`는 같은 값으로 본다).
fn same(a: &Value, b: &Value) -> bool {
    fn number(v: &Value) -> Option<f64> {
        #[expect(
            clippy::cast_precision_loss,
            reason = "비교용: 큰 정수는 그래프 매개변수에 쓰지 않는다"
        )]
        match v {
            Value::Int(i) => Some(*i as f64),
            Value::F32(f) => Some(f64::from(*f)),
            Value::F64(f) => Some(*f),
            _ => None,
        }
    }
    fn unwrap(v: &Value) -> &Value {
        match v {
            Value::Tuple(items) if items.len() == 1 => &items[0],
            other => other,
        }
    }
    let (a, b) = (unwrap(a), unwrap(b));
    match (number(a), number(b)) {
        (Some(x), Some(y)) => {
            x.to_bits() == y.to_bits() || (x - y).abs() <= f64::EPSILON * x.abs().max(1.0)
        }
        _ => match (a, b) {
            (Value::String(s), Value::Enum { variant, data })
            | (Value::Enum { variant, data }, Value::String(s)) => {
                **data == Value::Unit && s == variant
            }
            _ => a == b,
        },
    }
}
