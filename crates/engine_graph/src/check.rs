//! 그래프 검사 (`graph check`): 엔진을 켜지 않고 카탈로그만으로 그래프 파일의 오류를 찾는다.
//!
//! 사람(에디터)·AI(MCP)·CI(`rengine graph check`)가 같은 함수를 쓴다.
//!
//! | 검사 | 예 |
//! |---|---|
//! | 도메인·노드 종류 | `kind: "MoveToo"` → 모르는 종류 (비슷한 이름 제안) |
//! | 매개변수 | 모르는 이름, 값 타입 (`speed: "fast"`), 변수 이름·타입 (`target: "hp"`가 `Float`) |
//! | 핀 | 없는 노드·핀, 출력 → 입력 방향, 핀 타입, 연결 하나짜리 핀에 여럿, 필수 핀 끊김, 번호 핀 빈칸 |
//! | 구조 | 순환(도메인이 금지하면), 루트 없음·여럿, 루트에서 닿지 않는 노드(경고) |

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use engine_reflect::Value;
use serde::Serialize;

use crate::catalog::{Catalog, DomainSpec, NodeSpec, ParamType, PinSpec};
use crate::doc::{FORMAT, GraphDoc, PinRef};

/// 문제의 무게.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    /// 실행할 수 없다 (컴파일 거부).
    Error,
    /// 실행은 되지만 의도와 다를 가능성.
    Warning,
}

/// 문제 하나.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Issue {
    /// 무게.
    pub severity: Severity,
    /// 위치 (`nodes.chase.params.speed`, `edges.3`).
    pub path: String,
    /// 내용.
    pub message: String,
}

impl fmt::Display for Issue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mark = match self.severity {
            Severity::Error => "오류",
            Severity::Warning => "경고",
        };
        write!(f, "{mark} {}: {}", self.path, self.message)
    }
}

/// 오류가 하나라도 있는지.
#[must_use]
pub fn has_errors(issues: &[Issue]) -> bool {
    issues.iter().any(|i| i.severity == Severity::Error)
}

struct Checker<'a> {
    doc: &'a GraphDoc,
    domain: &'a DomainSpec,
    issues: Vec<Issue>,
}

impl Checker<'_> {
    fn error(&mut self, path: impl Into<String>, message: impl Into<String>) {
        self.issues.push(Issue {
            severity: Severity::Error,
            path: path.into(),
            message: message.into(),
        });
    }

    fn warning(&mut self, path: impl Into<String>, message: impl Into<String>) {
        self.issues.push(Issue {
            severity: Severity::Warning,
            path: path.into(),
            message: message.into(),
        });
    }
}

/// 그래프를 카탈로그로 검사한다. 순서: 위치(경로)순.
#[must_use]
pub fn check(doc: &GraphDoc, catalog: &Catalog) -> Vec<Issue> {
    let mut issues = Vec::new();
    if doc.version > FORMAT {
        issues.push(Issue {
            severity: Severity::Error,
            path: "version".to_owned(),
            message: format!(
                "이 엔진은 형식 {FORMAT}까지 읽습니다 (파일: {})",
                doc.version
            ),
        });
    }
    let Some(domain) = catalog.domain(&doc.domain) else {
        let known: Vec<&str> = catalog.domains.keys().map(String::as_str).collect();
        issues.push(Issue {
            severity: Severity::Error,
            path: "domain".to_owned(),
            message: format!(
                "모르는 도메인 {:?} (있는 것: {})",
                doc.domain,
                known.join(", ")
            ),
        });
        return issues;
    };
    let mut checker = Checker {
        doc,
        domain,
        issues,
    };
    checker.variables();
    checker.nodes();
    checker.edges();
    checker.structure();
    checker
        .issues
        .sort_by(|a, b| a.path.cmp(&b.path).then(a.severity.cmp(&b.severity)));
    checker.issues
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '-')
}

/// 편집 거리 (비슷한 이름 제안용).
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let next = (prev + usize::from(ca != *cb))
                .min(row[j] + 1)
                .min(row[j + 1] + 1);
            prev = row[j + 1];
            row[j + 1] = next;
        }
    }
    row[b.len()]
}

/// 비슷한 이름이 있으면 " (혹시 X?)".
fn suggest<'n>(name: &str, candidates: impl Iterator<Item = &'n str>) -> String {
    candidates
        .map(|c| (distance(&name.to_lowercase(), &c.to_lowercase()), c))
        .filter(|(d, _)| *d <= 2)
        .min()
        .map_or_else(String::new, |(_, c)| format!(" (혹시 {c}?)"))
}

impl Checker<'_> {
    fn variables(&mut self) {
        let doc = self.doc;
        for (name, ty) in &doc.variables {
            let path = format!("variables.{name}");
            if !valid_id(name) {
                self.error(&path, "변수 이름은 글자·숫자·_·-만 씁니다");
            }
            if !self.domain.variable_types.iter().any(|t| t == ty) {
                let hint = suggest(ty, self.domain.variable_types.iter().map(String::as_str));
                self.error(
                    path,
                    format!(
                        "모르는 타입 {ty}{hint} (쓸 수 있는 것: {})",
                        self.domain.variable_types.join(", ")
                    ),
                );
            }
        }
    }

    fn nodes(&mut self) {
        let doc = self.doc;
        for (id, node) in &doc.nodes {
            let path = format!("nodes.{id}");
            if !valid_id(id) {
                self.error(&path, "노드 ID는 글자·숫자·_·-만 씁니다 (`.`은 핀 구분자)");
            }
            let Some(spec) = self.domain.node(&node.kind) else {
                let hint = suggest(&node.kind, self.domain.nodes.keys().map(String::as_str));
                self.error(
                    format!("{path}.kind"),
                    format!("모르는 노드 종류 {:?}{hint}", node.kind),
                );
                continue;
            };
            for (name, value) in &node.params {
                let at = format!("{path}.params.{name}");
                match spec.param(name) {
                    None => {
                        let hint = suggest(name, spec.params.iter().map(|p| p.name.as_str()));
                        let names: Vec<&str> =
                            spec.params.iter().map(|p| p.name.as_str()).collect();
                        self.error(
                            at,
                            format!(
                                "{}에 없는 매개변수{hint} (있는 것: {})",
                                spec.name,
                                if names.is_empty() {
                                    "없음".to_owned()
                                } else {
                                    names.join(", ")
                                }
                            ),
                        );
                    }
                    Some(param) => self.param_value(&at, &param.ty, value),
                }
            }
            // 적지 않은 변수 이름 매개변수는 기본 이름으로 검사한다 (빈 이름이면 필수)
            for param in &spec.params {
                let ParamType::Key(expected) = &param.ty else {
                    continue;
                };
                if node.param(&param.name).is_some() {
                    continue;
                }
                let at = format!("{path}.params.{}", param.name);
                let default = engine_reflect::ron::from_str(&param.default).ok();
                match default
                    .as_ref()
                    .and_then(key_name)
                    .filter(|n| !n.is_empty())
                {
                    Some(name) => self.key(&at, name, expected.as_deref()),
                    None => self.error(
                        at,
                        format!(
                            "변수 이름이 필요합니다 ({}에 {} 매개변수를 적으세요)",
                            spec.name, param.name
                        ),
                    ),
                }
            }
        }
    }

    fn param_value(&mut self, path: &str, ty: &ParamType, value: &Value) {
        let ok = match ty {
            ParamType::Bool => matches!(value, Value::Bool(_)),
            ParamType::Int => matches!(value, Value::Int(_)),
            ParamType::Float => matches!(value, Value::Int(_) | Value::F32(_) | Value::F64(_)),
            ParamType::String => matches!(value, Value::String(_)),
            ParamType::Enum(variants) => {
                let name = match value {
                    Value::String(s) => Some(s.as_str()),
                    Value::Enum { variant, data } if **data == Value::Unit => {
                        Some(variant.as_str())
                    }
                    _ => None,
                };
                if let Some(name) = name
                    && !variants.iter().any(|v| v == name)
                {
                    let hint = suggest(name, variants.iter().map(String::as_str));
                    self.error(
                        path,
                        format!(
                            "{name}{hint}: 다음 중 하나여야 합니다: {}",
                            variants.join(", ")
                        ),
                    );
                    return;
                }
                name.is_some()
            }
            ParamType::Key(expected) => {
                let Some(name) = key_name(value) else {
                    self.error(
                        path,
                        format!("변수 이름(문자열)이어야 합니다 (지금: {})", value.kind()),
                    );
                    return;
                };
                self.key(path, name, expected.as_deref());
                return;
            }
            ParamType::Other => true,
        };
        if !ok {
            self.error(
                path,
                format!(
                    "{} 값이어야 합니다 (지금: {})",
                    type_label(ty),
                    value.kind()
                ),
            );
        }
    }

    fn key(&mut self, path: &str, name: &str, expected: Option<&str>) {
        let doc = self.doc;
        match doc.variables.get(name) {
            None => {
                let hint = suggest(name, doc.variables.keys().map(String::as_str));
                self.error(path, format!("변수 {name:?}가 variables에 없습니다{hint}"));
            }
            Some(actual) => {
                if let Some(expected) = expected
                    && actual != expected
                {
                    self.error(
                        path,
                        format!(
                            "변수 {name:?}는 {actual} 타입인데 여기에는 {expected}가 필요합니다"
                        ),
                    );
                }
            }
        }
    }
}

/// 변수 이름 매개변수의 값: `"target"`, `("target")`, `KeyEntity("target")`.
#[must_use]
pub fn key_name(value: &Value) -> Option<&str> {
    match value {
        Value::String(s) => Some(s),
        Value::Tuple(items) if items.len() == 1 => items[0].as_str(),
        Value::Enum { data, .. } => key_name(data),
        _ => None,
    }
}

fn type_label(ty: &ParamType) -> &'static str {
    match ty {
        ParamType::Bool => "bool",
        ParamType::Int => "정수",
        ParamType::Float => "실수",
        ParamType::String => "문자열",
        ParamType::Enum(_) => "enum 변형",
        ParamType::Key(_) => "변수 이름",
        ParamType::Other => "값",
    }
}

/// 핀 방향.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Output,
    Input,
}

impl Checker<'_> {
    /// 엣지 끝 핀을 찾는다. 없으면 오류를 남기고 `None`.
    fn pin(&mut self, path: &str, at: &PinRef, side: Side) -> Option<(&'static str, PinSpec)> {
        let label = if side == Side::Output { "from" } else { "to" };
        let doc = self.doc;
        let Some(node) = doc.nodes.get(&at.node) else {
            let hint = suggest(&at.node, doc.nodes.keys().map(String::as_str));
            self.error(
                format!("{path}.{label}"),
                format!("노드 {:?}가 없습니다{hint}", at.node),
            );
            return None;
        };
        let spec = self.domain.node(&node.kind)?;
        let (found, other) = match side {
            Side::Output => (spec.output_pin(&at.pin), spec.input_pin(&at.pin)),
            Side::Input => (spec.input_pin(&at.pin), spec.output_pin(&at.pin)),
        };
        if let Some(pin) = found {
            return Some((label, pin.clone()));
        }
        let pins = if side == Side::Output {
            &spec.outputs
        } else {
            &spec.inputs
        };
        let names: Vec<String> = pins
            .iter()
            .map(|p| {
                if p.variadic {
                    "0, 1, ..".to_owned()
                } else {
                    p.name.clone()
                }
            })
            .collect();
        let why = if other.is_some() {
            if side == Side::Output {
                " (입력 핀입니다: 엣지는 출력 → 입력)".to_owned()
            } else {
                " (출력 핀입니다: 엣지는 출력 → 입력)".to_owned()
            }
        } else {
            format!(
                " ({} {}: {})",
                spec.name,
                if side == Side::Output {
                    "출력"
                } else {
                    "입력"
                },
                if names.is_empty() {
                    "없음".to_owned()
                } else {
                    names.join(", ")
                }
            )
        };
        self.error(
            format!("{path}.{label}"),
            format!("핀 {at}이 없습니다{why}"),
        );
        None
    }

    fn edges(&mut self) {
        let doc = self.doc;
        let mut seen = BTreeSet::new();
        for (i, edge) in doc.edges.iter().enumerate() {
            let path = format!("edges.{i}");
            if !seen.insert(edge) {
                self.warning(&path, format!("같은 연결이 두 번 있습니다: {edge}"));
                continue;
            }
            let from = self.pin(&path, &edge.from, Side::Output);
            let to = self.pin(&path, &edge.to, Side::Input);
            if let (Some((_, a)), Some((_, b))) = (from, to)
                && a.ty != b.ty
                && a.ty != "any"
                && b.ty != "any"
            {
                self.error(
                    &path,
                    format!(
                        "핀 타입이 다릅니다: {} ({}) → {} ({})",
                        edge.from, a.ty, edge.to, b.ty
                    ),
                );
            }
            if edge.from.node == edge.to.node {
                self.error(&path, format!("노드가 자기 자신에 연결됩니다: {edge}"));
            }
        }
        // 핀마다 연결 수
        let mut outgoing: BTreeMap<&PinRef, Vec<usize>> = BTreeMap::new();
        let mut incoming: BTreeMap<&PinRef, Vec<usize>> = BTreeMap::new();
        for (i, edge) in doc.edges.iter().enumerate() {
            outgoing.entry(&edge.from).or_default().push(i);
            incoming.entry(&edge.to).or_default().push(i);
        }
        for (map, side) in [(&outgoing, Side::Output), (&incoming, Side::Input)] {
            for (pin, uses) in map {
                if uses.len() < 2 {
                    continue;
                }
                let Some(spec) = self.node_spec(&pin.node) else {
                    continue;
                };
                let pin_spec = match side {
                    Side::Output => spec.output_pin(&pin.pin),
                    Side::Input => spec.input_pin(&pin.pin),
                };
                if pin_spec.is_some_and(|p| !p.multi) {
                    let list: Vec<String> = uses.iter().map(|i| format!("edges.{i}")).collect();
                    let what = if side == Side::Input {
                        "부모(들어오는 연결)는 하나만"
                    } else {
                        "연결은 하나만"
                    };
                    self.error(
                        format!("edges.{}", uses[1]),
                        format!("핀 {pin}에 {what} 됩니다 ({})", list.join(", ")),
                    );
                }
            }
        }
    }

    fn node_spec(&self, id: &str) -> Option<&NodeSpec> {
        self.doc
            .nodes
            .get(id)
            .and_then(|n| self.domain.node(&n.kind))
    }

    fn structure(&mut self) {
        let doc = self.doc;
        // 필수 핀과 번호 핀 빈칸
        for (id, node) in &doc.nodes {
            let Some(spec) = self.domain.node(&node.kind) else {
                continue;
            };
            let spec = spec.clone();
            for pin in &spec.outputs {
                let used: Vec<u32> = doc
                    .edges
                    .iter()
                    .filter(|e| e.from.node == *id)
                    .filter_map(|e| {
                        if pin.variadic {
                            e.from.index()
                        } else {
                            (e.from.pin == pin.name).then_some(0)
                        }
                    })
                    .collect();
                self.pin_usage(id, pin, &used, "출력");
            }
            for pin in &spec.inputs {
                let used: Vec<u32> = doc
                    .edges
                    .iter()
                    .filter(|e| e.to.node == *id)
                    .filter_map(|e| {
                        if pin.variadic {
                            e.to.index()
                        } else {
                            (e.to.pin == pin.name).then_some(0)
                        }
                    })
                    .collect();
                self.pin_usage(id, pin, &used, "입력");
            }
        }
        if self.domain.acyclic {
            self.cycles();
        }
        if let Some(root_kind) = self.domain.root_kind.clone() {
            let roots: Vec<&String> = doc
                .nodes
                .iter()
                .filter(|(_, n)| n.kind == root_kind)
                .map(|(id, _)| id)
                .collect();
            match roots.as_slice() {
                [] => self.error(
                    "nodes",
                    format!("{root_kind} 노드가 하나 있어야 합니다 (없음)"),
                ),
                [root] => self.reachable(root),
                many => {
                    let names: Vec<&str> = many.iter().map(|s| s.as_str()).collect();
                    self.error(
                        "nodes",
                        format!("{root_kind} 노드는 하나만 (지금: {})", names.join(", ")),
                    );
                }
            }
        }
    }

    fn pin_usage(&mut self, id: &str, pin: &PinSpec, used: &[u32], side: &str) {
        let path = format!("nodes.{id}");
        if pin.variadic {
            let mut numbers = used.to_vec();
            numbers.sort_unstable();
            numbers.dedup();
            if pin.required && numbers.is_empty() {
                self.error(
                    &path,
                    format!("{side} 핀 0번에 연결이 필요합니다 (자식이 하나 이상)"),
                );
            }
            for (expected, actual) in (0u32..).zip(&numbers) {
                if expected != *actual {
                    self.error(&path, format!("{side} 번호 핀에 빈칸이 있습니다: {expected}번 없이 {actual}번 (순서 = 번호)"));
                    break;
                }
            }
        } else if pin.required && used.is_empty() {
            self.error(&path, format!("{side} 핀 {}에 연결이 필요합니다", pin.name));
        }
    }

    fn cycles(&mut self) {
        let doc = self.doc;
        let mut next: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for edge in &doc.edges {
            next.entry(edge.from.node.as_str())
                .or_default()
                .push(edge.to.node.as_str());
        }
        // 0 = 미방문, 1 = 방문 중, 2 = 끝
        let mut state: BTreeMap<&str, u8> = BTreeMap::new();
        let mut reported = false;
        for start in doc.nodes.keys() {
            if reported || state.get(start.as_str()).copied().unwrap_or(0) != 0 {
                continue;
            }
            let mut stack: Vec<(&str, usize)> = vec![(start.as_str(), 0)];
            let mut trail: Vec<&str> = vec![start.as_str()];
            state.insert(start.as_str(), 1);
            while let Some((node, i)) = stack.last().copied() {
                let children = next.get(node).map_or(&[][..], Vec::as_slice);
                if let Some(child) = children.get(i) {
                    if let Some(top) = stack.last_mut() {
                        top.1 += 1;
                    }
                    match state.get(child).copied().unwrap_or(0) {
                        0 => {
                            state.insert(child, 1);
                            stack.push((child, 0));
                            trail.push(child);
                        }
                        1 => {
                            let from = trail.iter().position(|n| n == child).unwrap_or(0);
                            let mut cycle: Vec<&str> = trail[from..].to_vec();
                            cycle.push(child);
                            self.error("edges", format!("순환이 있습니다: {}", cycle.join(" → ")));
                            reported = true;
                            break;
                        }
                        _ => {}
                    }
                } else {
                    state.insert(node, 2);
                    stack.pop();
                    trail.pop();
                }
            }
        }
    }

    fn reachable(&mut self, root: &str) {
        let doc = self.doc;
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        let mut todo = vec![root];
        while let Some(node) = todo.pop() {
            if seen.insert(node) {
                todo.extend(
                    doc.edges
                        .iter()
                        .filter(|e| e.from.node == node)
                        .map(|e| e.to.node.as_str()),
                );
            }
        }
        for id in doc.nodes.keys() {
            if !seen.contains(id.as_str()) {
                self.warning(
                    format!("nodes.{id}"),
                    format!("{root}에서 닿지 않아 실행되지 않습니다"),
                );
            }
        }
    }
}
