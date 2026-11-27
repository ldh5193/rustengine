//! 그래프 문서: 그래프 파일(`*.bt.ron` ..)의 내용을 엔진과 무관하게 다루는 모양.
//! 엔진 없이 도는 CLI(`rengine graph`)도 이 모양으로 읽고 검사·비교한다.
//!
//! ```ron
//! (
//!     version: 1,
//!     domain: "behavior_tree",
//!     variables: {
//!         "target": Entity,
//!     },
//!     nodes: {
//!         "chase": (kind: "MoveTo", params: (target: "target", speed: 140.0)),
//!         "root": (kind: "Root"),
//!     },
//!     edges: [
//!         (from: "root.child", to: "chase.in"),
//!     ],
//! )
//! ```
//!
//! 쓰기는 **정규형**: 변수·노드는 ID순, 엣지는 (출발 노드, 핀 번호)순. 읽고 다시 쓰면 같은 텍스트라
//! 에디터에서 저장해도 바뀐 노드의 줄만 diff에 나온다. 노드 위치는 이 파일에 없다 (사이드카 `*.layout.ron`).

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fmt::{self, Write as _};

use engine_reflect::Value;
use engine_reflect::ron::{self, ParseError};

/// 지원하는 그래프 형식 버전.
pub const FORMAT: u32 = 1;

/// 그래프 파일 하나.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct GraphDoc {
    /// 형식 버전 ([`FORMAT`]).
    pub version: u32,
    /// 도메인 이름 (`behavior_tree`). 카탈로그에서 노드 종류를 찾는 곳.
    pub domain: String,
    /// 그래프 변수 (이름 → 타입 이름). 비헤이비어 트리에서는 블랙보드 키.
    pub variables: BTreeMap<String, String>,
    /// 노드 (안정 문자열 ID → 노드).
    pub nodes: BTreeMap<String, NodeDoc>,
    /// 연결 (정규형에서는 정렬됨).
    pub edges: Vec<Edge>,
}

/// 노드 하나.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NodeDoc {
    /// 노드 종류 (카탈로그 이름, `MoveTo`).
    pub kind: String,
    /// 매개변수 (이름 → 값). 적지 않은 매개변수는 카탈로그 기본값.
    pub params: Vec<(String, Value)>,
    /// 사람용 메모 (의미 없음).
    pub comment: String,
}

impl NodeDoc {
    /// 종류만 있는 노드.
    #[must_use]
    pub fn new(kind: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            ..Self::default()
        }
    }

    /// 매개변수를 더한다 (빌더).
    #[must_use]
    pub fn with(mut self, name: &str, value: Value) -> Self {
        self.set_param(name, value);
        self
    }

    /// 매개변수 값.
    #[must_use]
    pub fn param(&self, name: &str) -> Option<&Value> {
        self.params.iter().find(|(k, _)| k == name).map(|(_, v)| v)
    }

    /// 매개변수를 넣거나 바꾼다.
    pub fn set_param(&mut self, name: &str, value: Value) {
        match self.params.iter_mut().find(|(k, _)| k == name) {
            Some(slot) => slot.1 = value,
            None => self.params.push((name.to_owned(), value)),
        }
    }
}

/// 핀 위치 `노드.핀` (`sel.0`, `chase.in`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PinRef {
    /// 노드 ID.
    pub node: String,
    /// 핀 이름.
    pub pin: String,
}

impl PinRef {
    /// 만든다.
    #[must_use]
    pub fn new(node: impl Into<String>, pin: impl Into<String>) -> Self {
        Self {
            node: node.into(),
            pin: pin.into(),
        }
    }

    /// `노드.핀` 텍스트를 읽는다 (첫 번째 `.`에서 나눈다).
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let (node, pin) = text.split_once('.')?;
        (!node.is_empty() && !pin.is_empty()).then(|| Self::new(node, pin))
    }

    /// 핀 이름이 번호면 그 번호 (가변 핀 `sel.2`).
    #[must_use]
    pub fn index(&self) -> Option<u32> {
        self.pin.parse().ok()
    }
}

impl fmt::Display for PinRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.node, self.pin)
    }
}

impl PartialOrd for PinRef {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for PinRef {
    /// 노드 ID 다음 핀. 번호 핀은 숫자 크기순 (`sel.2` < `sel.10`).
    fn cmp(&self, other: &Self) -> Ordering {
        self.node
            .cmp(&other.node)
            .then_with(|| match (self.index(), other.index()) {
                (Some(a), Some(b)) => a.cmp(&b),
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (None, None) => self.pin.cmp(&other.pin),
            })
    }
}

/// 연결 하나: 출력 핀 → 입력 핀.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Edge {
    /// 출력 핀.
    pub from: PinRef,
    /// 입력 핀.
    pub to: PinRef,
}

impl Edge {
    /// 만든다.
    #[must_use]
    pub fn new(from: PinRef, to: PinRef) -> Self {
        Self { from, to }
    }
}

impl fmt::Display for Edge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} → {}", self.from, self.to)
    }
}

/// 그래프 파일 읽기 오류.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GraphError {
    /// RON 문법 오류.
    #[error("{0}")]
    Parse(#[from] ParseError),
    /// 문법은 맞지만 그래프 모양이 아님.
    #[error("{path}: {message}")]
    Shape {
        /// 위치 (`nodes.chase.kind`).
        path: String,
        /// 내용.
        message: String,
    },
}

fn shape(path: impl Into<String>, message: impl Into<String>) -> GraphError {
    GraphError::Shape {
        path: path.into(),
        message: message.into(),
    }
}

fn fields<'v>(value: &'v Value, path: &str) -> Result<&'v [(String, Value)], GraphError> {
    match value {
        Value::Struct(fields) => Ok(fields),
        Value::Unit => Ok(&[]),
        other => Err(shape(
            path,
            format!("(이름: 값, ..) 모양이어야 합니다 (지금: {})", other.kind()),
        )),
    }
}

fn string(value: &Value, path: &str) -> Result<String, GraphError> {
    value.as_str().map(str::to_owned).ok_or_else(|| {
        shape(
            path,
            format!("문자열이어야 합니다 (지금: {})", value.kind()),
        )
    })
}

fn map<'v>(value: &'v Value, path: &str) -> Result<Vec<(String, &'v Value)>, GraphError> {
    let Value::Map(entries) = value else {
        return Err(shape(
            path,
            format!("맵 {{\"키\": 값}}이어야 합니다 (지금: {})", value.kind()),
        ));
    };
    let mut out: Vec<(String, &Value)> = Vec::with_capacity(entries.len());
    for (key, item) in entries {
        let key = string(key, path)?;
        if out.iter().any(|(k, _)| *k == key) {
            return Err(shape(format!("{path}.{key}"), "키가 두 번 나옵니다"));
        }
        out.push((key, item));
    }
    Ok(out)
}

impl GraphDoc {
    /// 빈 그래프.
    #[must_use]
    pub fn new(domain: impl Into<String>) -> Self {
        Self {
            version: FORMAT,
            domain: domain.into(),
            ..Self::default()
        }
    }

    /// RON 텍스트를 읽는다.
    ///
    /// # Errors
    /// 문법 오류(위치 포함) 또는 모양 오류(경로 포함).
    pub fn parse(text: &str) -> Result<Self, GraphError> {
        let value = ron::from_str(text)?;
        let mut doc = Self::default();
        let mut seen_version = false;
        for (name, item) in fields(&value, "(파일)")? {
            match name.as_str() {
                "version" => {
                    doc.version = item
                        .as_int()
                        .and_then(|v| u32::try_from(v).ok())
                        .ok_or_else(|| shape("version", "0 이상의 정수여야 합니다"))?;
                    seen_version = true;
                }
                "domain" => doc.domain = string(item, "domain")?,
                "variables" => {
                    for (key, ty) in map(item, "variables")? {
                        let path = format!("variables.{key}");
                        let ty = match ty {
                            Value::Enum { variant, data } if **data == Value::Unit => {
                                variant.clone()
                            }
                            other => string(other, &path)?,
                        };
                        doc.variables.insert(key, ty);
                    }
                }
                "nodes" => {
                    for (key, node) in map(item, "nodes")? {
                        let node = parse_node(node, &format!("nodes.{key}"))?;
                        doc.nodes.insert(key, node);
                    }
                }
                "edges" => {
                    let Value::List(items) = item else {
                        return Err(shape("edges", "리스트 [..]여야 합니다"));
                    };
                    for (i, edge) in items.iter().enumerate() {
                        doc.edges.push(parse_edge(edge, &format!("edges.{i}"))?);
                    }
                }
                other => return Err(shape(other, "알 수 없는 항목")),
            }
        }
        if !seen_version {
            return Err(shape("version", "필요합니다 (version: 1)"));
        }
        if doc.domain.is_empty() {
            return Err(shape("domain", "필요합니다 (domain: \"behavior_tree\")"));
        }
        Ok(doc)
    }

    /// 정규형 RON 텍스트.
    #[must_use]
    pub fn to_ron(&self) -> String {
        // String에 쓰는 write!는 실패하지 않으므로 결과를 버린다.
        let mut out = String::new();
        let _ = writeln!(out, "(\n    version: {},", self.version);
        let _ = writeln!(out, "    domain: {},", quoted(&self.domain));
        if self.variables.is_empty() {
            out.push_str("    variables: {},\n");
        } else {
            out.push_str("    variables: {\n");
            for (name, ty) in &self.variables {
                let _ = writeln!(out, "        {}: {ty},", quoted(name));
            }
            out.push_str("    },\n");
        }
        if self.nodes.is_empty() {
            out.push_str("    nodes: {},\n");
        } else {
            out.push_str("    nodes: {\n");
            for (id, node) in &self.nodes {
                let key = quoted(id);
                let indent = 8 + key.chars().count() + 2;
                let _ = writeln!(
                    out,
                    "        {key}: {},",
                    ron::to_string_at(&node.to_value(), indent)
                );
            }
            out.push_str("    },\n");
        }
        let mut edges = self.edges.clone();
        edges.sort();
        edges.dedup();
        if edges.is_empty() {
            out.push_str("    edges: [],\n");
        } else {
            out.push_str("    edges: [\n");
            for edge in &edges {
                let _ = writeln!(
                    out,
                    "        (from: {}, to: {}),",
                    quoted(&edge.from.to_string()),
                    quoted(&edge.to.to_string())
                );
            }
            out.push_str("    ],\n");
        }
        out.push_str(")\n");
        out
    }

    /// 엣지를 정규 순서로 정렬하고 중복을 없앤다.
    pub fn normalize(&mut self) {
        self.edges.sort();
        self.edges.dedup();
    }

    /// 핀에 들어오는 엣지들 (`to`가 이 노드).
    pub fn edges_into<'a>(&'a self, node: &'a str) -> impl Iterator<Item = &'a Edge> + 'a {
        self.edges.iter().filter(move |e| e.to.node == node)
    }

    /// 핀에서 나가는 엣지들 (`from`이 이 노드), 정규 순서.
    #[must_use]
    pub fn edges_from(&self, node: &str) -> Vec<&Edge> {
        let mut out: Vec<&Edge> = self.edges.iter().filter(|e| e.from.node == node).collect();
        out.sort();
        out
    }
}

impl NodeDoc {
    fn to_value(&self) -> Value {
        let mut fields = vec![("kind".to_owned(), Value::String(self.kind.clone()))];
        if !self.params.is_empty() {
            fields.push(("params".to_owned(), Value::Struct(self.params.clone())));
        }
        if !self.comment.is_empty() {
            fields.push(("comment".to_owned(), Value::String(self.comment.clone())));
        }
        Value::Struct(fields)
    }
}

fn parse_node(value: &Value, path: &str) -> Result<NodeDoc, GraphError> {
    let mut node = NodeDoc::default();
    for (name, item) in fields(value, path)? {
        let at = format!("{path}.{name}");
        match name.as_str() {
            "kind" => node.kind = string(item, &at)?,
            "params" => node.params = fields(item, &at)?.to_vec(),
            "comment" => node.comment = string(item, &at)?,
            _ => return Err(shape(at, "알 수 없는 항목 (kind, params, comment)")),
        }
    }
    if node.kind.is_empty() {
        return Err(shape(format!("{path}.kind"), "필요합니다"));
    }
    Ok(node)
}

fn parse_edge(value: &Value, path: &str) -> Result<Edge, GraphError> {
    let mut from = None;
    let mut to = None;
    for (name, item) in fields(value, path)? {
        let at = format!("{path}.{name}");
        let text = string(item, &at)?;
        let pin = PinRef::parse(&text).ok_or_else(|| {
            shape(
                &at,
                format!("\"노드.핀\" 모양이어야 합니다 (지금: {text:?})"),
            )
        })?;
        match name.as_str() {
            "from" => from = Some(pin),
            "to" => to = Some(pin),
            _ => return Err(shape(at, "알 수 없는 항목 (from, to)")),
        }
    }
    match (from, to) {
        (Some(from), Some(to)) => Ok(Edge { from, to }),
        _ => Err(shape(path, "from과 to가 모두 필요합니다")),
    }
}

/// 문자열을 RON 따옴표 문자열로.
fn quoted(s: &str) -> String {
    ron::to_string(&Value::String(s.to_owned()))
}
