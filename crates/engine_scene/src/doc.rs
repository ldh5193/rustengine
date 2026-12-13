//! 씬 문서: 씬 파일(`*.scene.ron`)의 내용을 월드와 무관하게 다루는 모양.

use std::fmt::Write as _;
use std::path::PathBuf;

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

impl SceneDoc {
    /// 모든 엔티티에서 컴포넌트 이름을 바꾼다 (저장 파일 버전 올리기). 바꾼 수.
    pub fn rename_component(&mut self, from: &str, to: &str) -> usize {
        let mut count = 0;
        for entity in &mut self.entities {
            for (name, _) in &mut entity.components {
                if name == from {
                    to.clone_into(name);
                    count += 1;
                }
            }
            entity.components.sort_by(|a, b| a.0.cmp(&b.0));
        }
        count
    }

    /// 컴포넌트의 필드 이름을 바꾼다. 바꾼 수.
    pub fn rename_field(&mut self, component: &str, from: &str, to: &str) -> usize {
        let mut count = 0;
        for entity in &mut self.entities {
            for (name, value) in &mut entity.components {
                if name != component {
                    continue;
                }
                if let Value::Struct(fields) = value {
                    for (field, _) in fields.iter_mut() {
                        if field == from {
                            to.clone_into(field);
                            count += 1;
                        }
                    }
                }
            }
        }
        count
    }

    /// 모든 엔티티에서 컴포넌트를 뺀다. 뺀 수.
    pub fn remove_component(&mut self, name: &str) -> usize {
        let mut count = 0;
        for entity in &mut self.entities {
            let before = entity.components.len();
            entity.components.retain(|(n, _)| n != name);
            count += before - entity.components.len();
        }
        count
    }
}

/// 씬 속 엔티티 하나.
#[derive(Debug, Clone, PartialEq)]
pub struct SceneEntityDoc {
    /// 파일 안에서 엔티티를 가리키는 안정적인 키 (`"player/weapon"`).
    pub key: String,
    /// 부모 엔티티의 키.
    pub parent: Option<String>,
    /// (컴포넌트 이름, 값). 이름순. 프리팹 인스턴스면 루트에 덮어쓸 부분 값.
    pub components: Vec<(String, Value)>,
    /// 프리팹 인스턴스 정보.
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

/// 씬 파일 저장·읽기 실패.
#[derive(Debug, thiserror::Error)]
pub enum SceneFileError {
    /// 저장할 씬을 만들 수 없다.
    #[error("{0}")]
    Save(Box<SceneError>),
    /// 파일을 쓸 수 없다.
    #[error("{0}")]
    Write(#[from] std::io::Error),
    /// 파일을 읽을 수 없다.
    #[error("{}: {source}", path.display())]
    Read {
        /// 읽으려던 파일.
        path: PathBuf,
        /// 운영체제가 알려 준 원인.
        source: std::io::Error,
    },
    /// 읽은 씬이 잘못됐다.
    #[error("{}: {source}", path.display())]
    Load {
        /// 읽은 파일.
        path: PathBuf,
        /// 씬 오류.
        source: Box<SceneError>,
    },
}

impl From<SceneError> for SceneFileError {
    fn from(error: SceneError) -> Self {
        Self::Save(Box::new(error))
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
    #[must_use]
    pub fn to_ron(&self) -> String {
        // String에 쓰는 write!는 실패하지 않는다.
        let mut out = String::new();
        let _ = writeln!(out, "(\n    format: {FORMAT},\n    entities: {{");
        for entity in &self.entities {
            let _ = writeln!(out, "        {}: (", ron::quote(&entity.key));
            if let Some(parent) = &entity.parent {
                let _ = writeln!(out, "            parent: {},", ron::quote(parent));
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
                    let key = ron::quote(name);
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

    /// 프리팹 인스턴스가 있는지.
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
