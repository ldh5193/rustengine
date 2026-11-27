//! 그래프 문서 → 실행용 트리 컴파일 (설계 §4.10 "로드 시 타입 지정 클로저열로 컴파일").
//!
//! 매개변수는 여기서 **한 번** 리플렉션으로 Rust 구조체가 되고, 실행 중에는 구조체 필드와 트레이트 호출만 쓴다.
//! 노드 번호는 루트에서 깊이 우선 순서 = UE의 실행 인덱스(작을수록 우선순위 높음).

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use engine_graph::{Catalog, GraphDoc, check};
use engine_reflect::{Reflect, Value};

use crate::nodes::{Abort, BtAction, Compare, Cooldown, IfBool, IfCompare, IfSet};

/// 노드가 시작될 때마다 새 액션을 만드는 원형.
pub(crate) trait ActionProto: Send + Sync {
    fn instantiate(&self) -> Box<dyn BtAction>;
}

struct Proto<T>(T);

impl<T: BtAction + Clone> ActionProto for Proto<T> {
    fn instantiate(&self) -> Box<dyn BtAction> {
        Box::new(self.0.clone())
    }
}

/// 매개변수 → 원형.
pub(crate) type ActionFactory = fn(&[(String, Value)]) -> Result<Arc<dyn ActionProto>, String>;

pub(crate) fn factory<T: BtAction + Clone + Reflect + Default>(
    params: &[(String, Value)],
) -> Result<Arc<dyn ActionProto>, String> {
    build::<T>(params).map(|t| Arc::new(Proto(t)) as Arc<dyn ActionProto>)
}

/// 등록된 액션 종류 (리소스).
#[derive(Default)]
pub struct BtActions {
    pub(crate) factories: HashMap<String, ActionFactory>,
}

/// 기본값 위에 그래프의 매개변수를 덮어써 `T`를 만든다.
///
/// # Errors
/// 값의 모양이 필드 타입과 다르면 원인.
pub fn build<T: Reflect + Default>(params: &[(String, Value)]) -> Result<T, String> {
    let mut value = T::default().to_value();
    if let Value::Struct(fields) = &mut value {
        for (name, param) in params {
            match fields.iter_mut().find(|(k, _)| k == name) {
                Some(slot) => slot.1 = param.clone(),
                None => return Err(format!("모르는 매개변수 {name}")),
            }
        }
    } else if !params.is_empty() {
        return Err("매개변수가 없는 노드입니다".to_owned());
    }
    T::from_value(&value).map_err(|e| e.to_string())
}

/// 조건.
#[derive(Debug, Clone)]
pub(crate) enum Condition {
    IsSet {
        key: String,
        negate: bool,
    },
    Compare {
        key: String,
        op: Compare,
        value: f64,
    },
    Bool {
        key: String,
        value: bool,
    },
}

/// 실행용 노드.
pub(crate) enum CNode {
    Root {
        child: usize,
    },
    Selector(Vec<usize>),
    Sequence(Vec<usize>),
    Decorator {
        cond: Condition,
        abort: Abort,
        child: usize,
    },
    Cooldown {
        seconds: f64,
        child: usize,
    },
    Task(Arc<dyn ActionProto>),
}

impl CNode {
    pub(crate) fn children(&self) -> Vec<usize> {
        match self {
            Self::Root { child } | Self::Decorator { child, .. } | Self::Cooldown { child, .. } => {
                vec![*child]
            }
            Self::Selector(c) | Self::Sequence(c) => c.clone(),
            Self::Task(_) => Vec::new(),
        }
    }
}

/// 컴파일된 트리. 같은 그래프를 쓰는 엔티티가 함께 쓴다 (`Arc`). 0번이 `Root`.
pub struct CompiledTree {
    /// 에셋 경로.
    pub path: String,
    pub(crate) nodes: Vec<CNode>,
    /// 노드 번호 → 그래프 노드 ID.
    pub ids: Vec<String>,
    /// 노드 번호 → 종류 이름.
    pub kinds: Vec<String>,
    /// 블랙보드 키 → 타입.
    pub variables: BTreeMap<String, String>,
}

impl CompiledTree {
    /// 노드 수.
    #[must_use]
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// 비었는지 (항상 루트가 있으므로 `false`).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// 노드 ID로 번호.
    #[must_use]
    pub fn index_of(&self, id: &str) -> Option<usize> {
        self.ids.iter().position(|i| i == id)
    }
}

struct Compiler<'a> {
    doc: &'a GraphDoc,
    actions: &'a BtActions,
    out: CompiledTree,
}

/// 그래프를 검사하고 컴파일한다. 오류가 하나라도 있으면 실행하지 않는다.
///
/// # Errors
/// 검사 오류·매개변수 변환 오류 목록 (경로: 내용).
pub fn compile(
    doc: &GraphDoc,
    path: &str,
    catalog: &Catalog,
    actions: &BtActions,
) -> Result<CompiledTree, Vec<String>> {
    let errors: Vec<String> = check(doc, catalog)
        .into_iter()
        .filter(|i| i.severity == engine_graph::Severity::Error)
        .map(|i| format!("{}: {}", i.path, i.message))
        .collect();
    if !errors.is_empty() {
        return Err(errors);
    }
    let Some(root) = doc
        .nodes
        .iter()
        .find(|(_, n)| n.kind == "Root")
        .map(|(id, _)| id.clone())
    else {
        return Err(vec!["Root 노드가 없습니다".to_owned()]);
    };
    let mut compiler = Compiler {
        doc,
        actions,
        out: CompiledTree {
            path: path.to_owned(),
            nodes: Vec::new(),
            ids: Vec::new(),
            kinds: Vec::new(),
            variables: doc.variables.clone(),
        },
    };
    compiler.visit(&root).map_err(|e| vec![e])?;
    Ok(compiler.out)
}

impl Compiler<'_> {
    fn visit(&mut self, id: &str) -> Result<usize, String> {
        let node = self
            .doc
            .nodes
            .get(id)
            .ok_or_else(|| format!("노드 {id}가 없습니다"))?;
        let index = self.out.nodes.len();
        self.out
            .nodes
            .push(CNode::Task(Arc::new(Proto(crate::nodes::Wait::default()))));
        self.out.ids.push(id.to_owned());
        self.out.kinds.push(node.kind.clone());
        let mut children = Vec::new();
        for edge in self.doc.edges_from(id) {
            let to = edge.to.node.clone();
            children.push(self.visit(&to)?);
        }
        let first = || {
            children
                .first()
                .copied()
                .ok_or_else(|| format!("nodes.{id}: 자식이 필요합니다"))
        };
        let at = |e: String| format!("nodes.{id}.params: {e}");
        let compiled = match node.kind.as_str() {
            "Root" => CNode::Root { child: first()? },
            "Selector" => CNode::Selector(children.clone()),
            "Sequence" => CNode::Sequence(children.clone()),
            "IfSet" => {
                let p: IfSet = build(&node.params).map_err(at)?;
                CNode::Decorator {
                    cond: Condition::IsSet {
                        key: p.key.0,
                        negate: p.negate,
                    },
                    abort: p.abort,
                    child: first()?,
                }
            }
            "IfCompare" => {
                let p: IfCompare = build(&node.params).map_err(at)?;
                CNode::Decorator {
                    cond: Condition::Compare {
                        key: p.key.0,
                        op: p.op,
                        value: p.value,
                    },
                    abort: p.abort,
                    child: first()?,
                }
            }
            "IfBool" => {
                let p: IfBool = build(&node.params).map_err(at)?;
                CNode::Decorator {
                    cond: Condition::Bool {
                        key: p.key.0,
                        value: p.value,
                    },
                    abort: p.abort,
                    child: first()?,
                }
            }
            "Cooldown" => {
                let p: Cooldown = build(&node.params).map_err(at)?;
                CNode::Cooldown {
                    seconds: p.seconds,
                    child: first()?,
                }
            }
            kind => {
                let factory = self.actions.factories.get(kind).ok_or_else(|| {
                    format!("nodes.{id}: 액션 {kind}가 등록되지 않았습니다 (register_bt_action)")
                })?;
                CNode::Task(factory(&node.params).map_err(at)?)
            }
        };
        self.out.nodes[index] = compiled;
        Ok(index)
    }
}
