//! 씬 문서: 씬 파일(`*.scene.ron`)의 내용을 월드와 무관하게 다루는 모양.
//! 엔진 없이 도는 CLI(`rengine`)도 이 모양으로 읽고 비교한다.
//!
//! ```ron
//! (
//!     format: 1,
//!     entities: {
//!         "player": (
//!             components: {
//!                 "Health": (current: 50.0),
//!                 "Name": ("Player"),
//!             },
//!         ),
//!         "player/weapon": (
//!             parent: "player",
//!             components: {"Name": ("Weapon")},
//!         ),
//!     },
//! )
//! ```

use std::fmt::Write as _;

use engine_ecs::HierarchyError;
use engine_reflect::ron::{self, ParseError};
use engine_reflect::{ReflectError, Value};

use crate::prefab::{self, PrefabUse};

/// 지원하는 씬 형식 버전.
pub const FORMAT: i128 = 1;

/// 씬 파일 하나.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SceneDoc {
    /// 엔티티 목록 (파일에 적힌 순서).
    pub entities: Vec<SceneEntityDoc>,
}

/// 씬 속 엔티티 하나.
#[derive(Debug, Clone, PartialEq)]
pub struct SceneEntityDoc {
    /// 파일 안에서 엔티티를 가리키는 안정적인 키 (`"player/weapon"`). 런타임 `Entity` 번호는 저장하지 않는다.
    pub key: String,
    /// 부모 엔티티의 키.
    pub parent: Option<String>,
    /// (컴포넌트 이름, 값). 이름순. 프리팹 인스턴스면 루트에 덮어쓸 부분 값.
    pub components: Vec<(String, Value)>,
    /// 프리팹 인스턴스면 원본·뺀 컴포넌트·자식 덮어쓰기 (`docs/plans/prefabs.md`).
    pub prefab: Option<PrefabUse>,
}

impl SceneEntityDoc {
    /// 부모·프리팹 없는 엔티티.
    #[must_use]
    pub fn new(key: impl Into<String>, components: Vec<(String, Value)>) -> Self {
        Self {
            key: key.into(),
            parent: None,
            components,
            prefab: None,
        }
    }
}

/// 씬 읽기·적용 실패.
#[derive(Debug, thiserror::Error)]
pub enum SceneError {
    /// RON 문법 오류.
    #[error("RON 문법 오류 {0}")]
    Parse(#[from] ParseError),
    /// 씬 파일 구조가 기대와 다름.
    #[error("{path}: {message}")]
    Shape {
        /// 위치.
        path: String,
        /// 내용.
        message: String,
    },
    /// 지원하지 않는 형식 버전.
    #[error("지원하지 않는 씬 형식 {0} (지원: {FORMAT})")]
    Format(i128),
    /// 컴포넌트 값이 타입과 맞지 않음.
    #[error("{path}: {source}")]
    Component {
        /// 위치.
        path: String,
        /// 원인.
        #[source]
        source: ReflectError,
    },
    /// 부모 키가 씬에 없음.
    #[error("엔티티 `{child}`의 부모 `{parent}`가 씬에 없습니다")]
    UnknownParent {
        /// 자식 키.
        child: String,
        /// 없는 부모 키.
        parent: String,
    },
    /// 부모 지정 실패 (순환 등).
    #[error("{0}")]
    Hierarchy(#[from] HierarchyError),
}

fn quoted(text: &str) -> String {
    ron::to_string(&Value::String(text.to_owned()))
}

fn shape(path: impl Into<String>, message: impl Into<String>) -> SceneError {
    SceneError::Shape {
        path: path.into(),
        message: message.into(),
    }
}

fn entries<'v>(value: &'v Value, path: &str) -> Result<&'v [(Value, Value)], SceneError> {
    match value {
        Value::Map(entries) => Ok(entries),
        other => Err(shape(
            path,
            format!("맵 {{..}}이어야 하는데 {}입니다", other.kind()),
        )),
    }
}

fn key_str<'v>(key: &'v Value, path: &str) -> Result<&'v str, SceneError> {
    key.as_str().ok_or_else(|| {
        shape(
            path,
            format!("키는 문자열이어야 하는데 {}입니다", key.kind()),
        )
    })
}

impl SceneDoc {
    /// 씬 파일 텍스트를 읽는다.
    ///
    /// # Errors
    /// 문법 오류, 구조 오류, 형식 버전 불일치.
    pub fn parse(text: &str) -> Result<Self, SceneError> {
        let root = ron::from_str(text)?;
        let Value::Struct(fields) = &root else {
            return Err(shape(
                "(최상위)",
                "(format: 1, entities: {..}) 모양이어야 합니다",
            ));
        };
        for (name, _) in fields {
            if name != "format" && name != "entities" {
                return Err(shape(
                    name.clone(),
                    "알 수 없는 항목 (허용: format, entities)",
                ));
            }
        }
        match root.field("format").and_then(Value::as_int) {
            Some(FORMAT) => {}
            Some(other) => return Err(SceneError::Format(other)),
            None => return Err(shape("format", "형식 버전(정수)이 필요합니다")),
        }
        let mut entities = Vec::new();
        let list = root
            .field("entities")
            .map_or(Ok(&[][..]), |v| entries(v, "entities"))?;
        for (key, body) in list {
            let key = key_str(key, "entities")?.to_owned();
            let path = format!("entities.{key}");
            let Value::Struct(items) = body else {
                return Err(shape(
                    path,
                    "(parent: .., components: {..}) 모양이어야 합니다",
                ));
            };
            let mut parent = None;
            let mut prefab = None;
            let mut components = Vec::new();
            for (name, value) in items {
                match name.as_str() {
                    "parent" => {
                        parent = Some(
                            value
                                .as_str()
                                .ok_or_else(|| {
                                    shape(format!("{path}.parent"), "문자열 키여야 합니다")
                                })?
                                .to_owned(),
                        );
                    }
                    "prefab" => {
                        prefab = Some(PrefabUse::from_value(value, &format!("{path}.prefab"))?);
                    }
                    "components" => {
                        for (component, value) in entries(value, &format!("{path}.components"))? {
                            let name = key_str(component, &format!("{path}.components"))?;
                            components.push((name.to_owned(), value.clone()));
                        }
                    }
                    other => {
                        return Err(shape(
                            format!("{path}.{other}"),
                            "알 수 없는 항목 (허용: parent, prefab, components)",
                        ));
                    }
                }
            }
            components.sort_by(|a, b| a.0.cmp(&b.0));
            entities.push(SceneEntityDoc {
                key,
                parent,
                components,
                prefab,
            });
        }
        Ok(Self { entities })
    }

    /// 값 트리로 바꾼다.
    #[must_use]
    pub fn to_value(&self) -> Value {
        let entities = self
            .entities
            .iter()
            .map(|e| {
                let mut body = Vec::new();
                if let Some(parent) = &e.parent {
                    body.push(("parent".to_owned(), Value::String(parent.clone())));
                }
                if let Some(prefab) = &e.prefab {
                    body.push(("prefab".to_owned(), prefab.to_value()));
                }
                body.push((
                    "components".to_owned(),
                    Value::Map(
                        e.components
                            .iter()
                            .map(|(n, v)| (Value::String(n.clone()), v.clone()))
                            .collect(),
                    ),
                ));
                (Value::String(e.key.clone()), Value::Struct(body))
            })
            .collect();
        Value::Struct(vec![
            ("format".to_owned(), Value::Int(FORMAT)),
            ("entities".to_owned(), Value::Map(entities)),
        ])
    }

    /// 씬 파일 텍스트로 쓴다 (끝에 줄바꿈).
    ///
    /// 배치 규칙 (diff 친화): 엔티티 본문과 컴포넌트 목록은 **항상 한 줄에 하나**.
    /// 그래야 컴포넌트 하나를 추가·수정해도 그 줄만 바뀐다. 컴포넌트 값은 80칸 안이면 한 줄.
    #[must_use]
    pub fn to_ron(&self) -> String {
        // String에 쓰는 write!는 실패하지 않으므로 결과를 버린다.
        let mut out = String::new();
        let _ = writeln!(out, "(\n    format: {FORMAT},\n    entities: {{");
        for entity in &self.entities {
            let _ = writeln!(out, "        {}: (", quoted(&entity.key));
            if let Some(parent) = &entity.parent {
                let _ = writeln!(out, "            parent: {},", quoted(parent));
            }
            if let Some(prefab) = &entity.prefab {
                out.push_str("            ");
                prefab::write_ron(&mut out, prefab, 12);
            }
            if entity.components.is_empty() {
                out.push_str("            components: {},\n");
            } else {
                out.push_str("            components: {\n");
                for (name, value) in &entity.components {
                    let key = quoted(name);
                    let indent = 16 + key.chars().count() + 2;
                    let _ = writeln!(
                        out,
                        "                {key}: {},",
                        ron::to_string_at(value, indent)
                    );
                }
                out.push_str("            },\n");
            }
            out.push_str("        ),\n");
        }
        out.push_str("    },\n)\n");
        out
    }

    /// 프리팹 인스턴스가 있는지 (있으면 [`crate::prefab::expand`]로 펼친 뒤 월드에 만든다).
    #[must_use]
    pub fn has_prefabs(&self) -> bool {
        self.entities.iter().any(|e| e.prefab.is_some())
    }

    /// 키로 엔티티를 찾는다.
    #[must_use]
    pub fn entity(&self, key: &str) -> Option<&SceneEntityDoc> {
        self.entities.iter().find(|e| e.key == key)
    }
}
