//! JSON ↔ 값 트리, 그리고 타입 정보 → JSON Schema.
//!
//! 원격 명령(설계 §5)의 인자와 결과는 JSON이다. JSON에는 `f32`/`f64`, enum, 튜플 구분이 없으므로
//! **타입 정보를 보면서** 변환한다.
//!
//! | Rust 타입 | JSON |
//! |---|---|
//! | 구조체 `Health { current, max }` | `{"current": 30.0, "max": 30.0}` |
//! | 필드 하나짜리 튜플 구조체 `Name(String)` | `"Slime"` (감싸지 않음) |
//! | 튜플 구조체 `Pair(a, b)` | `[a, b]` |
//! | 데이터 없는 변형 `Team::Enemy` | `"Enemy"` |
//! | 데이터 있는 변형 `State::Walk(1.0)` / `Attack { .. }` | `{"Walk": 1.0}` / `{"Attack": {..}}` |
//! | `Option<T>` | `null` 또는 값 |
//!
//! UE 대응: `FJsonObjectConverter::UStructToJsonObject` — 다만 UE는 `UPROPERTY`만 보고 변환하고,
//! 여기는 [`TypeInfo`]를 본다.

use serde_json::{Map, Number, Value as Json, json};

use crate::{FieldInfo, ReflectError, TypeInfo, TypeKind, Value, VariantKind};

/// 스키마를 펼칠 최대 깊이 (자기 자신을 담는 타입에서 무한 재귀를 막는다).
const MAX_DEPTH: usize = 16;

// ---------------------------------------------------------------- 값 → JSON

/// 값 트리를 JSON으로 바꾼다. 타입 정보로 newtype·enum 모양을 정한다.
#[must_use]
pub fn to_json(value: &Value, info: &TypeInfo) -> Json {
    match (&info.kind, value) {
        (TypeKind::TupleStruct(fields), Value::Tuple(items)) if fields.len() == 1 => items
            .first()
            .map_or(Json::Null, |item| to_json(item, &(fields[0].type_info)())),
        (TypeKind::TupleStruct(fields), Value::Tuple(items)) => Json::Array(
            items
                .iter()
                .zip(fields.iter())
                .map(|(item, field)| to_json(item, &(field.type_info)()))
                .collect(),
        ),
        (TypeKind::Struct(fields), Value::Struct(entries)) => struct_to_json(entries, fields),
        (TypeKind::Enum(variants), Value::Enum { variant, data }) => {
            let Some(found) = variants.iter().find(|v| v.name == variant) else {
                return to_json_untyped(value);
            };
            match (&found.kind, data.as_ref()) {
                (VariantKind::Unit, _) => Json::String(variant.clone()),
                (VariantKind::Tuple(fields), Value::Tuple(items)) if fields.len() == 1 => {
                    let inner = items
                        .first()
                        .map_or(Json::Null, |item| to_json(item, &(fields[0].type_info)()));
                    json!({ variant.as_str(): inner })
                }
                (VariantKind::Tuple(fields), Value::Tuple(items)) => {
                    let inner = items
                        .iter()
                        .zip(fields.iter())
                        .map(|(item, field)| to_json(item, &(field.type_info)()))
                        .collect();
                    json!({ variant.as_str(): Json::Array(inner) })
                }
                (VariantKind::Struct(fields), Value::Struct(entries)) => {
                    json!({ variant.as_str(): struct_to_json(entries, fields) })
                }
                _ => to_json_untyped(value),
            }
        }
        (TypeKind::List(item), Value::List(items) | Value::Tuple(items)) => {
            let item = item();
            Json::Array(items.iter().map(|v| to_json(v, &item)).collect())
        }
        (TypeKind::Option(_), Value::Option(None)) => Json::Null,
        (TypeKind::Option(inner), Value::Option(Some(v))) => to_json(v, &inner()),
        (TypeKind::Option(inner), other) => to_json(other, &inner()),
        _ => to_json_untyped(value),
    }
}

fn struct_to_json(entries: &[(String, Value)], fields: &[FieldInfo]) -> Json {
    let mut map = Map::new();
    for (key, value) in entries {
        let json = fields.iter().find(|f| f.name == key).map_or_else(
            || to_json_untyped(value),
            |f| to_json(value, &(f.type_info)()),
        );
        map.insert(key.clone(), json);
    }
    Json::Object(map)
}

/// 타입 정보 없이 값 트리를 JSON으로 바꾼다 (모양만 보고 변환).
#[must_use]
pub fn to_json_untyped(value: &Value) -> Json {
    match value {
        Value::Unit | Value::Option(None) => Json::Null,
        Value::Bool(b) => Json::Bool(*b),
        Value::Int(i) => int_to_json(*i),
        Value::F32(v) => f32_to_json(*v),
        Value::F64(v) => Number::from_f64(*v).map_or(Json::Null, Json::Number),
        Value::String(s) => Json::String(s.clone()),
        Value::List(items) | Value::Tuple(items) => {
            Json::Array(items.iter().map(to_json_untyped).collect())
        }
        Value::Struct(entries) => Json::Object(
            entries
                .iter()
                .map(|(k, v)| (k.clone(), to_json_untyped(v)))
                .collect(),
        ),
        Value::Map(entries) => Json::Object(
            entries
                .iter()
                .map(|(k, v)| {
                    let key = match k {
                        Value::String(s) => s.clone(),
                        other => to_json_untyped(other).to_string(),
                    };
                    (key, to_json_untyped(v))
                })
                .collect(),
        ),
        Value::Enum { variant, data } => match data.as_ref() {
            Value::Unit => Json::String(variant.clone()),
            other => json!({ variant.as_str(): to_json_untyped(other) }),
        },
        Value::Option(Some(v)) => to_json_untyped(v),
    }
}

fn int_to_json(i: i128) -> Json {
    if let Ok(v) = i64::try_from(i) {
        Json::from(v)
    } else if let Ok(v) = u64::try_from(i) {
        Json::from(v)
    } else {
        Json::String(i.to_string())
    }
}

/// `f32`를 가장 짧은 10진 표기 그대로 JSON 숫자로 (`0.1f32` → `0.1`, `0.10000000149..`가 아님).
fn f32_to_json(v: f32) -> Json {
    format!("{v}")
        .parse::<f64>()
        .ok()
        .and_then(Number::from_f64)
        .map_or(Json::Null, Json::Number)
}

// ---------------------------------------------------------------- JSON → 값

/// JSON을 타입 정보에 맞춰 값 트리로 바꾼다. 결과는 `T::from_value`에 넣을 수 있다.
///
/// 구조체에서 빠진 `Option` 필드는 `None`으로 채운다. 다른 필드가 빠지면 `from_value`가 알려준다.
///
/// # Errors
/// JSON 모양이 타입과 맞지 않거나, 없는 필드·변형 이름을 쓰면 [`ReflectError`]. 위치는 `a.b: ` 형식.
pub fn from_json(json: &Json, info: &TypeInfo) -> Result<Value, ReflectError> {
    match &info.kind {
        TypeKind::Primitive => primitive_from_json(json, info.name),
        TypeKind::Unit => Ok(Value::Unit),
        TypeKind::Struct(fields) => match json {
            Json::Object(map) => struct_from_json(map, fields, info.name),
            Json::Null if fields.is_empty() => Ok(Value::Struct(Vec::new())),
            Json::Null => struct_from_json(&Map::new(), fields, info.name),
            other => Err(mismatch("객체 {..}", other)),
        },
        TypeKind::TupleStruct(fields) => tuple_from_json(json, fields).map(Value::Tuple),
        TypeKind::Enum(variants) => {
            let (name, data) = match json {
                Json::String(s) => (s.as_str(), &Json::Null),
                Json::Object(map) if map.len() == 1 => {
                    let Some((k, v)) = map.iter().next() else {
                        return Err(mismatch("변형 이름 문자열 또는 {\"변형\": 데이터}", json));
                    };
                    (k.as_str(), v)
                }
                other => {
                    return Err(mismatch("변형 이름 문자열 또는 {\"변형\": 데이터}", other));
                }
            };
            let Some(variant) = variants.iter().find(|v| v.name == name) else {
                return Err(ReflectError::UnknownVariant {
                    type_name: info.name,
                    variant: name.to_owned(),
                });
            };
            let data = match variant.kind {
                VariantKind::Unit => Value::Unit,
                VariantKind::Tuple(fields) => {
                    Value::Tuple(tuple_from_json(data, fields).map_err(|e| e.at(name))?)
                }
                VariantKind::Struct(fields) => match data {
                    Json::Object(map) => {
                        struct_from_json(map, fields, info.name).map_err(|e| e.at(name))?
                    }
                    other => return Err(mismatch("객체 {..}", other).at(name)),
                },
            };
            Ok(Value::Enum {
                variant: name.to_owned(),
                data: Box::new(data),
            })
        }
        TypeKind::List(item) => match json {
            Json::Array(items) => {
                let item = item();
                items
                    .iter()
                    .enumerate()
                    .map(|(i, v)| from_json(v, &item).map_err(|e| e.at(&i.to_string())))
                    .collect::<Result<_, _>>()
                    .map(Value::List)
            }
            other => Err(mismatch("배열 [..]", other)),
        },
        TypeKind::Option(inner) => match json {
            Json::Null => Ok(Value::Option(None)),
            other => from_json(other, &inner()).map(|v| Value::Option(Some(Box::new(v)))),
        },
    }
}

fn struct_from_json(
    map: &Map<String, Json>,
    fields: &[FieldInfo],
    type_name: &'static str,
) -> Result<Value, ReflectError> {
    if let Some(unknown) = map.keys().find(|k| !fields.iter().any(|f| f.name == *k)) {
        return Err(ReflectError::UnknownField {
            type_name,
            field: unknown.clone(),
            expected: field_list(fields),
        });
    }
    let mut entries = Vec::with_capacity(fields.len());
    for field in fields {
        let info = (field.type_info)();
        match map.get(field.name) {
            Some(json) => entries.push((
                field.name.to_owned(),
                from_json(json, &info).map_err(|e| e.at(field.name))?,
            )),
            None if matches!(info.kind, TypeKind::Option(_)) => {
                entries.push((field.name.to_owned(), Value::Option(None)));
            }
            None => {}
        }
    }
    Ok(Value::Struct(entries))
}

fn tuple_from_json(json: &Json, fields: &[FieldInfo]) -> Result<Vec<Value>, ReflectError> {
    match (json, fields) {
        (Json::Array(items), _) if fields.len() != 1 || items.len() == 1 => {
            if items.len() != fields.len() {
                return Err(ReflectError::Length {
                    expected: fields.len(),
                    found: items.len(),
                });
            }
            items
                .iter()
                .zip(fields)
                .enumerate()
                .map(|(i, (v, f))| from_json(v, &(f.type_info)()).map_err(|e| e.at(&i.to_string())))
                .collect()
        }
        // 필드 하나짜리는 감싸지 않은 값: Name("Slime") == "Slime"
        (other, [field]) => Ok(vec![from_json(other, &(field.type_info)())?]),
        (other, _) => Err(mismatch("배열 [..]", other)),
    }
}

fn primitive_from_json(json: &Json, name: &'static str) -> Result<Value, ReflectError> {
    match (name, json) {
        (JsonValue::TYPE_NAME, any) => Ok(from_json_untyped(any)),
        ("bool", Json::Bool(b)) => Ok(Value::Bool(*b)),
        ("String", Json::String(s)) => Ok(Value::String(s.clone())),
        ("f32", Json::Number(n)) => {
            let v = n.as_f64().unwrap_or_default();
            #[expect(
                clippy::cast_possible_truncation,
                reason = "JSON 숫자는 f64로 오므로 f32 필드에 넣을 때 정밀도를 줄이는 것이 의도"
            )]
            Ok(Value::F32(v as f32))
        }
        ("f64", Json::Number(n)) => Ok(Value::F64(n.as_f64().unwrap_or_default())),
        (int, Json::Number(n)) if is_int_name(int) => n
            .as_i64()
            .map(i128::from)
            .or_else(|| n.as_u64().map(i128::from))
            .map(Value::Int)
            .ok_or_else(|| ReflectError::OutOfRange {
                type_name: name,
                value: n.to_string(),
            }),
        ("bool", other) => Err(mismatch("true/false", other)),
        ("String", other) => Err(mismatch("문자열", other)),
        (_, other) => Err(mismatch("숫자", other)),
    }
}

/// 타입 정보 없이 JSON을 값 트리로 (객체 → 구조체, 숫자 → 정수 또는 f64, null → `()`).
#[must_use]
pub fn from_json_untyped(json: &Json) -> Value {
    match json {
        Json::Null => Value::Unit,
        Json::Bool(b) => Value::Bool(*b),
        Json::Number(n) => n
            .as_i64()
            .map(i128::from)
            .or_else(|| n.as_u64().map(i128::from))
            .map_or_else(|| Value::F64(n.as_f64().unwrap_or_default()), Value::Int),
        Json::String(s) => Value::String(s.clone()),
        Json::Array(items) => Value::List(items.iter().map(from_json_untyped).collect()),
        Json::Object(map) => Value::Struct(
            map.iter()
                .map(|(k, v)| (k.clone(), from_json_untyped(v)))
                .collect(),
        ),
    }
}

/// 모양을 정하지 않은 JSON 값. 명령 인자에서 "아무 값이나" 받는 칸에 쓴다
/// (`component.set`의 `value`처럼 어떤 타입이 올지 실행 중에야 아는 경우).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct JsonValue(pub Json);

impl JsonValue {
    /// 스키마·타입 정보에서 쓰는 이름.
    pub const TYPE_NAME: &'static str = "json";
}

impl crate::Reflect for JsonValue {
    fn type_info() -> TypeInfo {
        TypeInfo {
            name: Self::TYPE_NAME,
            type_path: "engine_reflect::json::JsonValue",
            docs: "아무 JSON 값",
            kind: TypeKind::Primitive,
        }
    }

    fn to_value(&self) -> Value {
        from_json_untyped(&self.0)
    }

    fn from_value(value: &Value) -> Result<Self, ReflectError> {
        Ok(Self(to_json_untyped(value)))
    }
}

fn is_int_name(name: &str) -> bool {
    matches!(
        name,
        "i8" | "i16" | "i32" | "i64" | "u8" | "u16" | "u32" | "u64"
    )
}

fn json_kind(json: &Json) -> &'static str {
    match json {
        Json::Null => "null",
        Json::Bool(_) => "bool",
        Json::Number(_) => "숫자",
        Json::String(_) => "문자열",
        Json::Array(_) => "배열 [..]",
        Json::Object(_) => "객체 {..}",
    }
}

fn mismatch(expected: &'static str, found: &Json) -> ReflectError {
    ReflectError::Mismatch {
        expected,
        found: json_kind(found),
        path: String::new(),
    }
}

fn field_list(fields: &[FieldInfo]) -> String {
    fields.iter().map(|f| f.name).collect::<Vec<_>>().join(", ")
}

// ---------------------------------------------------------------- 필드 경로

/// 값 트리 안의 한 위치를 `.`으로 이은 경로로 찾아 JSON 값으로 바꾼다.
/// 경로는 필드 이름(`max`), 튜플·리스트 번호(`0`), enum 변형의 필드(`Attack.power`)로 이뤄진다.
/// 빈 경로는 값 전체.
///
/// ```ignore
/// set_path(&mut value, &Health::type_info(), "max", &json!(50.0))?;
/// ```
///
/// # Errors
/// 경로가 타입에 없거나 JSON이 그 위치의 타입과 맞지 않으면 [`ReflectError`].
pub fn set_path(
    value: &mut Value,
    info: &TypeInfo,
    path: &str,
    json: &Json,
) -> Result<(), ReflectError> {
    let segments: Vec<&str> = if path.is_empty() {
        Vec::new()
    } else {
        path.split('.').collect()
    };
    set_segments(value, info, &segments, json)
}

fn set_segments(
    value: &mut Value,
    info: &TypeInfo,
    segments: &[&str],
    json: &Json,
) -> Result<(), ReflectError> {
    let Some((&first, rest)) = segments.split_first() else {
        *value = from_json(json, info)?;
        return Ok(());
    };
    let no_path = || ReflectError::UnknownField {
        type_name: info.name,
        field: first.to_owned(),
        expected: path_choices(info),
    };
    match (&info.kind, value) {
        (TypeKind::Struct(fields), Value::Struct(entries)) => {
            let field = fields
                .iter()
                .find(|f| f.name == first)
                .ok_or_else(no_path)?;
            let child_info = (field.type_info)();
            let slot = if let Some(index) = entries.iter().position(|(k, _)| k == first) {
                &mut entries[index].1
            } else {
                entries.push((first.to_owned(), Value::Unit));
                let last = entries.len() - 1;
                &mut entries[last].1
            };
            set_segments(slot, &child_info, rest, json).map_err(|e| e.at(first))
        }
        (TypeKind::TupleStruct(fields), Value::Tuple(items)) => {
            let index: usize = first.parse().map_err(|_| no_path())?;
            let field = fields.get(index).ok_or_else(no_path)?;
            let slot = items.get_mut(index).ok_or_else(no_path)?;
            set_segments(slot, &(field.type_info)(), rest, json).map_err(|e| e.at(first))
        }
        (TypeKind::List(item), Value::List(items) | Value::Tuple(items)) => {
            let index: usize = first.parse().map_err(|_| no_path())?;
            let found = items.len();
            let slot = items.get_mut(index).ok_or(ReflectError::Length {
                expected: index + 1,
                found,
            })?;
            set_segments(slot, &item(), rest, json).map_err(|e| e.at(first))
        }
        (TypeKind::Option(inner), Value::Option(Some(slot))) => {
            set_segments(slot, &inner(), segments, json)
        }
        (TypeKind::Enum(variants), Value::Enum { variant, data }) if variant == first => {
            let found = variants
                .iter()
                .find(|v| v.name == first)
                .ok_or_else(no_path)?;
            let fake = TypeInfo {
                name: found.name,
                type_path: info.type_path,
                docs: found.docs,
                kind: match found.kind {
                    VariantKind::Unit => TypeKind::Unit,
                    VariantKind::Tuple(fields) => TypeKind::TupleStruct(fields),
                    VariantKind::Struct(fields) => TypeKind::Struct(fields),
                },
            };
            set_segments(data, &fake, rest, json).map_err(|e| e.at(first))
        }
        _ => Err(no_path()),
    }
}

fn path_choices(info: &TypeInfo) -> String {
    match &info.kind {
        TypeKind::Struct(fields) => field_list(fields),
        TypeKind::TupleStruct(fields) => (0..fields.len())
            .map(|i| i.to_string())
            .collect::<Vec<_>>()
            .join(", "),
        TypeKind::List(_) => "번호 (0, 1, ..)".to_owned(),
        TypeKind::Enum(variants) => format!(
            "현재 변형 이름 ({})",
            variants
                .iter()
                .map(|v| v.name)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        _ => "(하위 경로 없음)".to_owned(),
    }
}

// ---------------------------------------------------------------- JSON Schema

/// 타입 정보로 JSON Schema(2020-12의 일부)를 만든다. 문서 주석이 `description`이 된다.
/// MCP 도구의 `inputSchema`, `cmd.describe`가 쓴다.
#[must_use]
pub fn schema(info: &TypeInfo) -> Json {
    let mut out = schema_at(info, 0);
    if !info.docs.is_empty()
        && let Json::Object(map) = &mut out
    {
        map.entry("description")
            .or_insert_with(|| Json::String(info.docs.to_owned()));
    }
    out
}

fn schema_at(info: &TypeInfo, depth: usize) -> Json {
    if depth > MAX_DEPTH {
        return json!({});
    }
    match &info.kind {
        TypeKind::Primitive => primitive_schema(info.name),
        TypeKind::Unit => {
            json!({ "type": "object", "properties": {}, "additionalProperties": false })
        }
        TypeKind::Struct(fields) => object_schema(fields, depth),
        TypeKind::TupleStruct(fields) if fields.len() == 1 => {
            schema_at(&(fields[0].type_info)(), depth + 1)
        }
        TypeKind::TupleStruct(fields) => tuple_schema(fields, depth),
        TypeKind::Enum(variants) => {
            if variants.iter().all(|v| matches!(v.kind, VariantKind::Unit)) {
                return json!({
                    "type": "string",
                    "enum": variants.iter().map(|v| v.name).collect::<Vec<_>>(),
                });
            }
            let options: Vec<Json> = variants
                .iter()
                .map(|v| {
                    let mut option = match v.kind {
                        VariantKind::Unit => json!({ "const": v.name }),
                        VariantKind::Tuple(fields) => {
                            let inner = if let [field] = fields {
                                schema_at(&(field.type_info)(), depth + 1)
                            } else {
                                tuple_schema(fields, depth)
                            };
                            single_key(v.name, inner)
                        }
                        VariantKind::Struct(fields) => {
                            single_key(v.name, object_schema(fields, depth))
                        }
                    };
                    describe(&mut option, v.docs);
                    option
                })
                .collect();
            json!({ "oneOf": options })
        }
        TypeKind::List(item) => json!({ "type": "array", "items": schema_at(&item(), depth + 1) }),
        TypeKind::Option(inner) => {
            json!({ "anyOf": [schema_at(&inner(), depth + 1), { "type": "null" }] })
        }
    }
}

fn single_key(name: &str, inner: Json) -> Json {
    let mut properties = Map::new();
    properties.insert(name.to_owned(), inner);
    json!({
        "type": "object",
        "properties": properties,
        "required": [name],
        "additionalProperties": false,
    })
}

fn object_schema(fields: &[FieldInfo], depth: usize) -> Json {
    let mut properties = Map::new();
    let mut required = Vec::new();
    for field in fields {
        let info = (field.type_info)();
        let mut schema = schema_at(&info, depth + 1);
        describe(&mut schema, field.docs);
        if !matches!(info.kind, TypeKind::Option(_)) {
            required.push(field.name);
        }
        properties.insert(field.name.to_owned(), schema);
    }
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false,
    })
}

fn tuple_schema(fields: &[FieldInfo], depth: usize) -> Json {
    let items: Vec<Json> = fields
        .iter()
        .map(|f| schema_at(&(f.type_info)(), depth + 1))
        .collect();
    json!({
        "type": "array",
        "prefixItems": items,
        "minItems": fields.len(),
        "maxItems": fields.len(),
    })
}

fn describe(schema: &mut Json, docs: &str) {
    if !docs.is_empty()
        && let Json::Object(map) = schema
    {
        map.insert("description".to_owned(), Json::String(docs.to_owned()));
    }
}

fn primitive_schema(name: &str) -> Json {
    match name {
        "bool" => json!({ "type": "boolean" }),
        "String" => json!({ "type": "string" }),
        "f32" | "f64" => json!({ "type": "number" }),
        "i8" => json!({ "type": "integer", "minimum": i8::MIN, "maximum": i8::MAX }),
        "i16" => json!({ "type": "integer", "minimum": i16::MIN, "maximum": i16::MAX }),
        "i32" => json!({ "type": "integer", "minimum": i32::MIN, "maximum": i32::MAX }),
        "i64" => json!({ "type": "integer", "minimum": i64::MIN, "maximum": i64::MAX }),
        "u8" => json!({ "type": "integer", "minimum": 0, "maximum": u8::MAX }),
        "u16" => json!({ "type": "integer", "minimum": 0, "maximum": u16::MAX }),
        "u32" => json!({ "type": "integer", "minimum": 0, "maximum": u32::MAX }),
        "u64" => json!({ "type": "integer", "minimum": 0, "maximum": u64::MAX }),
        _ => json!({}),
    }
}

/// JSON 객체를 기존 값에 덮어쓴다. 적은 필드만 바뀌고 나머지는 그대로 남는다 (중첩 구조체도 같은 규칙).
/// 객체가 아닌 JSON이면 값 전체를 바꾼다.
///
/// ```ignore
/// // Health { current: 30, max: 30 } + {"max": 50} → Health { current: 30, max: 50 }
/// merge_json(&mut value, &Health::type_info(), &json!({"max": 50}))?;
/// ```
///
/// # Errors
/// 없는 필드이거나 값이 타입과 맞지 않으면 [`ReflectError`].
pub fn merge_json(value: &mut Value, info: &TypeInfo, json: &Json) -> Result<(), ReflectError> {
    let (TypeKind::Struct(fields), Value::Struct(entries), Json::Object(map)) =
        (&info.kind, &mut *value, json)
    else {
        *value = from_json(json, info)?;
        return Ok(());
    };
    for (key, child) in map {
        let Some(field) = fields.iter().find(|f| f.name == key) else {
            return Err(ReflectError::UnknownField {
                type_name: info.name,
                field: key.clone(),
                expected: field_list(fields),
            });
        };
        let index = if let Some(index) = entries.iter().position(|(k, _)| k == key) {
            index
        } else {
            entries.push((key.clone(), Value::Unit));
            entries.len() - 1
        };
        merge_json(&mut entries[index].1, &(field.type_info)(), child).map_err(|e| e.at(key))?;
    }
    Ok(())
}
