//! 레이아웃 사이드카 `*.layout.ron`: 에디터의 노드 위치. **의미 없음** — 지워도 자동 배치로 다시 만든다.
//!
//! 그래프 파일과 나눈 이유: 노드를 끌어 옮기는 일이 그래프 diff에 섞이지 않게 (설계 §4.10).
//! UE는 노드 위치가 같은 `.uasset` 안에 있고, 비헤이비어 트리는 자식 순서까지 x 좌표로 정한다.
//!
//! ```ron
//! (
//!     version: 1,
//!     nodes: {
//!         "root": (0.0, 0.0),
//!         "sel": (220.0, 0.0),
//!     },
//! )
//! ```

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use engine_reflect::{Value, ron};

use crate::doc::{GraphDoc, GraphError};

/// 가로 간격 (깊이 한 단계).
pub const COLUMN: f32 = 240.0;
/// 세로 간격 (잎 하나).
pub const ROW: f32 = 110.0;

/// 노드 위치들.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Layout {
    /// 노드 ID → 왼쪽 위 (x, y).
    pub nodes: BTreeMap<String, [f32; 2]>,
}

/// 그래프 파일 경로 → 레이아웃 경로 (`ai/guard.bt.ron` → `ai/guard.bt.layout.ron`).
#[must_use]
pub fn layout_path(graph_path: &str) -> String {
    graph_path.strip_suffix(".ron").map_or_else(
        || format!("{graph_path}.layout.ron"),
        |stem| format!("{stem}.layout.ron"),
    )
}

fn shape(path: &str, message: &str) -> GraphError {
    GraphError::Shape {
        path: path.to_owned(),
        message: message.to_owned(),
    }
}

fn number(value: &Value) -> Option<f32> {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        reason = "화면 좌표: f32 정밀도로 충분"
    )]
    match value {
        Value::F32(v) => Some(*v),
        Value::F64(v) => Some(*v as f32),
        Value::Int(v) => Some(*v as f32),
        _ => None,
    }
}

impl Layout {
    /// 텍스트를 읽는다.
    ///
    /// # Errors
    /// 문법·모양 오류.
    pub fn parse(text: &str) -> Result<Self, GraphError> {
        let value = ron::from_str(text)?;
        let mut layout = Self::default();
        let Some(Value::Map(entries)) = value.field("nodes") else {
            return Err(shape("nodes", "맵 {\"노드\": (x, y)}이 필요합니다"));
        };
        for (key, item) in entries {
            let Some(id) = key.as_str() else {
                return Err(shape("nodes", "키는 노드 ID 문자열"));
            };
            let pos = match item {
                Value::Tuple(xy) if xy.len() == 2 => number(&xy[0]).zip(number(&xy[1])),
                _ => None,
            };
            let Some((x, y)) = pos else {
                return Err(shape(&format!("nodes.{id}"), "(x, y) 실수 두 개"));
            };
            layout.nodes.insert(id.to_owned(), [x, y]);
        }
        Ok(layout)
    }

    /// 텍스트 (노드 ID순, 소수점 아래 버림 — 좌표 흔들림이 diff를 만들지 않게).
    #[must_use]
    pub fn to_ron(&self) -> String {
        let mut out = String::from("(\n    version: 1,\n    nodes: {\n");
        for (id, [x, y]) in &self.nodes {
            let _ = writeln!(
                out,
                "        {}: ({:.1}, {:.1}),",
                ron::to_string(&Value::String(id.clone())),
                x.round(),
                y.round()
            );
        }
        out.push_str("    },\n)\n");
        out
    }

    /// 그래프의 노드 중 위치가 없는 것을 자동 배치로 채우고, 없어진 노드는 지운다.
    pub fn fill(&mut self, doc: &GraphDoc) {
        self.nodes.retain(|id, _| doc.nodes.contains_key(id));
        let auto = auto_layout(doc);
        for (id, pos) in auto.nodes {
            self.nodes.entry(id).or_insert(pos);
        }
    }
}

/// 자동 배치: 들어오는 연결이 없는 노드(루트)에서 시작해 깊이 = 열, 잎 순서 = 행. 부모는 자식들 가운데.
/// 순서는 출력 핀 순서(자식 순서)를 따른다. 순환이 있어도 끝난다 (방문한 노드는 다시 보지 않음).
#[must_use]
pub fn auto_layout(doc: &GraphDoc) -> Layout {
    let has_parent: BTreeSet<&str> = doc.edges.iter().map(|e| e.to.node.as_str()).collect();
    let roots: Vec<&str> = doc
        .nodes
        .keys()
        .map(String::as_str)
        .filter(|id| !has_parent.contains(id))
        .collect();
    let mut layout = Layout::default();
    let mut placed: BTreeSet<String> = BTreeSet::new();
    let mut next_row = 0.0f32;
    for root in roots {
        place(doc, root, 0, &mut next_row, &mut placed, &mut layout);
    }
    // 순환 안에만 있는 노드들
    let rest: Vec<String> = doc
        .nodes
        .keys()
        .filter(|id| !placed.contains(*id))
        .cloned()
        .collect();
    for id in rest {
        place(doc, &id, 0, &mut next_row, &mut placed, &mut layout);
    }
    layout
}

fn place(
    doc: &GraphDoc,
    id: &str,
    depth: u16,
    next_row: &mut f32,
    placed: &mut BTreeSet<String>,
    layout: &mut Layout,
) -> f32 {
    if !placed.insert(id.to_owned()) {
        return layout.nodes.get(id).map_or(*next_row, |p| p[1]);
    }
    let children: Vec<String> = doc
        .edges_from(id)
        .iter()
        .map(|e| e.to.node.clone())
        .collect();
    let mut ys = Vec::new();
    for child in &children {
        if !placed.contains(child) {
            ys.push(place(doc, child, depth + 1, next_row, placed, layout));
        }
    }
    let y = if ys.is_empty() {
        let y = *next_row;
        *next_row += ROW;
        y
    } else {
        f32::midpoint(ys[0], ys[ys.len() - 1])
    };
    layout
        .nodes
        .insert(id.to_owned(), [f32::from(depth) * COLUMN, y]);
    y
}
