//! 스키마: 게임의 컴포넌트 타입 정보를 JSON 파일(`.engine/schema.json`)로 내보낸다.
//! 엔진을 켜지 않는 도구(`rengine asset check`)가 이 파일만으로 씬을 검증한다 (설계 §4.7.6).
//!
//! UE와 비교: UE 에셋은 엔진(또는 커맨드렛)이 떠야 타입을 알 수 있다. 여기서는 타입 정보가 텍스트 파일로 있다.

use std::collections::BTreeMap;

use engine_reflect::{FieldInfo, TypeInfo, TypeKind, Value, VariantKind, ron};
use serde::{Deserialize, Serialize};

use crate::defaults::fill_defaults;
use crate::doc::SceneDoc;
use crate::registry::TypeRegistry;

/// 스키마 파일 형식 버전.
pub const SCHEMA_FORMAT: u32 = 1;

/// 스키마 파일 전체.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Schema {
    /// 형식 버전.
    pub format: u32,
    /// 씬에 쓸 수 있는 컴포넌트: 이름 → (타입 키, 기본값 RON).
    pub components: BTreeMap<String, ComponentSchema>,
    /// 컴포넌트에서 닿는 모든 타입: 타입 키 → 모양.
    pub types: BTreeMap<String, TypeSchema>,
}

/// 컴포넌트 하나.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ComponentSchema {
    /// `types`의 키.
    #[serde(rename = "type")]
    pub type_key: String,
    /// `Default::default()` 값 (RON 텍스트).
    pub default: String,
}

/// 타입 하나.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TypeSchema {
    /// Rust 타입 경로.
    pub path: String,
    /// 문서 주석.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub docs: String,
    /// 모양.
    #[serde(flatten)]
    pub kind: KindSchema,
}

/// 타입 모양.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum KindSchema {
    /// 이름 있는 필드.
    Struct {
        /// 필드 목록 (선언 순서).
        fields: Vec<FieldSchema>,
    },
    /// 번호 필드.
    TupleStruct {
        /// 필드 목록.
        fields: Vec<FieldSchema>,
    },
    /// 필드 없음.
    Unit,
    /// enum.
    Enum {
        /// 변형 목록.
        variants: Vec<VariantSchema>,
    },
    /// 기본 타입.
    Primitive,
    /// 리스트.
    List {
        /// 요소 타입 키.
        item: String,
    },
    /// 옵션.
    Option {
        /// 안쪽 타입 키.
        some: String,
    },
}

/// 필드 하나.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FieldSchema {
    /// 필드 이름.
    pub name: String,
    /// `types`의 키.
    #[serde(rename = "type")]
    pub type_key: String,
    /// 문서 주석.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub docs: String,
}

/// enum 변형 하나.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VariantSchema {
    /// 변형 이름.
    pub name: String,
    /// `unit` / `tuple` / `struct`.
    pub shape: String,
    /// 데이터 필드.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<FieldSchema>,
    /// 문서 주석.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub docs: String,
}

fn fields_schema(
    fields: &[FieldInfo],
    types: &mut BTreeMap<String, TypeSchema>,
) -> Vec<FieldSchema> {
    fields
        .iter()
        .map(|f| {
            let info = (f.type_info)();
            collect(&info, types);
            FieldSchema {
                name: f.name.to_owned(),
                type_key: info.key(),
                docs: f.docs.to_owned(),
            }
        })
        .collect()
}

fn collect(info: &TypeInfo, types: &mut BTreeMap<String, TypeSchema>) {
    let key = info.key();
    if types.contains_key(&key) {
        return;
    }
    // 재귀 타입에 대비해 자리를 먼저 잡는다.
    types.insert(
        key.clone(),
        TypeSchema {
            path: info.type_path.to_owned(),
            docs: info.docs.to_owned(),
            kind: KindSchema::Primitive,
        },
    );
    let kind = match &info.kind {
        TypeKind::Struct(fields) => KindSchema::Struct {
            fields: fields_schema(fields, types),
        },
        TypeKind::TupleStruct(fields) => KindSchema::TupleStruct {
            fields: fields_schema(fields, types),
        },
        TypeKind::Unit => KindSchema::Unit,
        TypeKind::Primitive => KindSchema::Primitive,
        TypeKind::List(item) => {
            let item = item();
            collect(&item, types);
            KindSchema::List { item: item.key() }
        }
        TypeKind::Option(some) => {
            let some = some();
            collect(&some, types);
            KindSchema::Option { some: some.key() }
        }
        TypeKind::Enum(variants) => KindSchema::Enum {
            variants: variants
                .iter()
                .map(|v| {
                    let (shape, fields) = match &v.kind {
                        VariantKind::Unit => ("unit", Vec::new()),
                        VariantKind::Tuple(f) => ("tuple", fields_schema(f, types)),
                        VariantKind::Struct(f) => ("struct", fields_schema(f, types)),
                    };
                    VariantSchema {
                        name: v.name.to_owned(),
                        shape: shape.to_owned(),
                        fields,
                        docs: v.docs.to_owned(),
                    }
                })
                .collect(),
        },
    };
    if let Some(entry) = types.get_mut(&key) {
        entry.kind = kind;
    }
}

/// 레지스트리에서 스키마를 만든다.
#[must_use]
pub fn export(registry: &TypeRegistry) -> Schema {
    let mut types = BTreeMap::new();
    let mut components = BTreeMap::new();
    for registration in registry.iter() {
        collect(registration.info(), &mut types);
        components.insert(
            registration.name().to_owned(),
            ComponentSchema {
                type_key: registration.info().key(),
                default: ron::to_string(registration.default_value()),
            },
        );
    }
    Schema {
        format: SCHEMA_FORMAT,
        components,
        types,
    }
}

/// 검증 문제 하나.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Issue {
    /// 위치 (`entities.player.components.Health.max`).
    pub path: String,
    /// 내용.
    pub message: String,
}

impl Schema {
    /// 씬 문서를 스키마로 검증한다. 빠진 필드는 문제가 아니다 (기본값).
    #[must_use]
    pub fn validate(&self, doc: &SceneDoc) -> Vec<Issue> {
        let mut issues = Vec::new();
        let keys: std::collections::HashSet<&str> =
            doc.entities.iter().map(|e| e.key.as_str()).collect();
        for entity in &doc.entities {
            let base = format!("entities.{}", entity.key);
            if let Some(parent) = &entity.parent
                && !keys.contains(parent.as_str())
            {
                issues.push(Issue {
                    path: format!("{base}.parent"),
                    message: format!("부모 `{parent}`가 씬에 없습니다"),
                });
            }
            for (name, value) in &entity.components {
                let path = format!("{base}.components.{name}");
                match self.components.get(name) {
                    Some(component) => self.check(value, &component.type_key, &path, &mut issues),
                    None => issues.push(Issue {
                        path,
                        message: format!(
                            "스키마에 없는 컴포넌트 (등록된 것: {})",
                            self.components
                                .keys()
                                .cloned()
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                    }),
                }
            }
        }
        issues
    }

    fn check(&self, value: &Value, type_key: &str, path: &str, issues: &mut Vec<Issue>) {
        match self.types.get(type_key) {
            Some(ty) => self.check_kind(value, &ty.kind, type_key, path, issues),
            None => push(
                issues,
                path,
                format!("스키마에 타입 `{type_key}` 정보가 없습니다"),
            ),
        }
    }

    fn check_kind(
        &self,
        value: &Value,
        kind: &KindSchema,
        type_key: &str,
        path: &str,
        issues: &mut Vec<Issue>,
    ) {
        match kind {
            KindSchema::Primitive => {
                if let Some(message) = check_primitive(value, type_key) {
                    push(issues, path, message);
                }
            }
            KindSchema::Struct { fields } => {
                self.check_struct(value, kind, fields, type_key, path, issues);
            }
            KindSchema::TupleStruct { fields } => {
                self.check_tuple(value, kind, fields, type_key, path, issues);
            }
            KindSchema::Unit => {
                if !matches!(value, Value::Unit) && value != &Value::Struct(Vec::new()) {
                    push(
                        issues,
                        path,
                        format!("()여야 하는데 {}입니다", value.kind()),
                    );
                }
            }
            KindSchema::Enum { variants } => {
                self.check_enum(value, variants, type_key, path, issues);
            }
            KindSchema::List { item } => match value {
                Value::List(items) | Value::Tuple(items) => {
                    for (i, v) in items.iter().enumerate() {
                        self.check(v, item, &format!("{path}.{i}"), issues);
                    }
                }
                other => push(
                    issues,
                    path,
                    format!("리스트 [..]여야 하는데 {}입니다", other.kind()),
                ),
            },
            KindSchema::Option { some } => match value {
                Value::Option(None) => {}
                Value::Option(Some(inner)) => self.check(inner, some, path, issues),
                other => self.check(other, some, path, issues),
            },
        }
    }

    fn check_struct(
        &self,
        value: &Value,
        kind: &KindSchema,
        fields: &[FieldSchema],
        type_key: &str,
        path: &str,
        issues: &mut Vec<Issue>,
    ) {
        let given: &[(String, Value)] = match value {
            Value::Struct(f) => f,
            Value::Unit => &[],
            Value::Enum { variant, data } if variant == type_key => {
                return self.check_kind(data, kind, type_key, path, issues);
            }
            other => {
                return push(
                    issues,
                    path,
                    format!("구조체 (a: ..)여야 하는데 {}입니다", other.kind()),
                );
            }
        };
        for (name, v) in given {
            let field_path = format!("{path}.{name}");
            match fields.iter().find(|f| &f.name == name) {
                Some(f) => self.check(v, &f.type_key, &field_path, issues),
                None => push(
                    issues,
                    &field_path,
                    format!(
                        "`{type_key}`에 없는 필드 (있는 필드: {})",
                        fields
                            .iter()
                            .map(|f| f.name.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                ),
            }
        }
    }

    fn check_tuple(
        &self,
        value: &Value,
        kind: &KindSchema,
        fields: &[FieldSchema],
        type_key: &str,
        path: &str,
        issues: &mut Vec<Issue>,
    ) {
        let items: &[Value] = match value {
            Value::Tuple(items) => items,
            Value::Unit => &[],
            Value::Enum { variant, data } if variant == type_key => {
                return self.check_kind(data, kind, type_key, path, issues);
            }
            other if fields.len() == 1 => std::slice::from_ref(other),
            other => {
                return push(
                    issues,
                    path,
                    format!("튜플 (..)이어야 하는데 {}입니다", other.kind()),
                );
            }
        };
        if items.len() != fields.len() {
            return push(
                issues,
                path,
                format!("요소 {}개가 필요한데 {}개입니다", fields.len(), items.len()),
            );
        }
        for (i, (v, f)) in items.iter().zip(fields).enumerate() {
            self.check(v, &f.type_key, &format!("{path}.{i}"), issues);
        }
    }

    fn check_enum(
        &self,
        value: &Value,
        variants: &[VariantSchema],
        type_key: &str,
        path: &str,
        issues: &mut Vec<Issue>,
    ) {
        let (name, data) = match value {
            Value::Enum { variant, data } => (variant.as_str(), data.as_ref()),
            Value::String(s) => (s.as_str(), &Value::Unit),
            other => {
                return push(
                    issues,
                    path,
                    format!("enum 변형이어야 하는데 {}입니다", other.kind()),
                );
            }
        };
        let Some(variant) = variants.iter().find(|v| v.name == name) else {
            return push(
                issues,
                path,
                format!(
                    "`{type_key}`에 `{name}` 변형이 없습니다 (있는 변형: {})",
                    variants
                        .iter()
                        .map(|v| v.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            );
        };
        let variant_kind = match variant.shape.as_str() {
            "tuple" => KindSchema::TupleStruct {
                fields: variant.fields.clone(),
            },
            "struct" => KindSchema::Struct {
                fields: variant.fields.clone(),
            },
            _ => KindSchema::Unit,
        };
        self.check_kind(data, &variant_kind, name, path, issues);
    }

    /// 씬 문서의 모든 컴포넌트에 기본값을 채운 사본을 만든다 (`rengine asset show`).
    #[must_use]
    pub fn fill_defaults(&self, doc: &SceneDoc) -> SceneDoc {
        let mut filled = doc.clone();
        let mut ignored = Vec::new();
        for entity in &mut filled.entities {
            for (name, value) in &mut entity.components {
                if let Some(default) = self
                    .components
                    .get(name)
                    .and_then(|c| ron::from_str(&c.default).ok())
                {
                    *value = fill_defaults(&default, value, name, &mut ignored);
                }
            }
        }
        filled
    }
}

fn push(issues: &mut Vec<Issue>, path: &str, message: String) {
    issues.push(Issue {
        path: path.to_owned(),
        message,
    });
}

fn check_primitive(value: &Value, type_key: &str) -> Option<String> {
    let ok = match type_key {
        "f32" | "f64" => matches!(value, Value::F32(_) | Value::F64(_) | Value::Int(_)),
        "bool" => matches!(value, Value::Bool(_)),
        "String" => matches!(value, Value::String(_)),
        "i8" | "i16" | "i32" | "i64" | "u8" | "u16" | "u32" | "u64" => {
            let Value::Int(i) = value else {
                return Some(format!("정수여야 하는데 {}입니다", value.kind()));
            };
            let (min, max): (i128, i128) = match type_key {
                "i8" => (i8::MIN.into(), i8::MAX.into()),
                "i16" => (i16::MIN.into(), i16::MAX.into()),
                "i32" => (i32::MIN.into(), i32::MAX.into()),
                "i64" => (i64::MIN.into(), i64::MAX.into()),
                "u8" => (0, u8::MAX.into()),
                "u16" => (0, u16::MAX.into()),
                "u32" => (0, u32::MAX.into()),
                _ => (0, u64::MAX.into()),
            };
            if (min..=max).contains(i) {
                return None;
            }
            return Some(format!(
                "{i}은(는) {type_key} 범위({min}..={max})를 벗어납니다"
            ));
        }
        _ => true,
    };
    (!ok).then(|| format!("{type_key}여야 하는데 {}입니다", value.kind()))
}
