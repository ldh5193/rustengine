//! 리플렉션 값([`Value`]) ↔ Luau 값.

use engine_reflect::Value;
use mlua::{Lua, Table, Value as LuaValue};

/// 변환 실패: 필드 경로와 원인.
#[derive(Debug)]
pub struct ConvertError {
    /// 필드 경로.
    pub path: String,
    /// 원인.
    pub message: String,
}

impl std::fmt::Display for ConvertError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.path.is_empty() {
            write!(f, "{}", self.message)
        } else {
            write!(f, "{}: {}", self.path, self.message)
        }
    }
}

fn fail(path: &str, message: impl Into<String>) -> ConvertError {
    ConvertError {
        path: path.to_owned(),
        message: message.into(),
    }
}

fn join(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_owned()
    } else {
        format!("{path}.{key}")
    }
}

/// Luau 값의 종류 이름 (에러 메시지용).
#[must_use]
pub fn lua_kind(value: &LuaValue) -> &'static str {
    match value {
        LuaValue::Nil => "nil",
        LuaValue::Boolean(_) => "boolean",
        LuaValue::Integer(_) | LuaValue::Number(_) => "number",
        LuaValue::String(_) => "string",
        LuaValue::Table(_) => "table",
        LuaValue::Function(_) => "function",
        _ => "기타 값",
    }
}

/// `Value` → Luau 값.
///
/// # Errors
/// Luau 메모리 부족 등 mlua 에러.
pub fn to_lua(lua: &Lua, value: &Value) -> mlua::Result<LuaValue> {
    Ok(match value {
        Value::Unit => LuaValue::Table(lua.create_table()?),
        Value::Bool(b) => LuaValue::Boolean(*b),
        #[expect(
            clippy::cast_precision_loss,
            reason = "Luau의 수는 f64 하나뿐 (2^53까지 정확)"
        )]
        Value::Int(i) => LuaValue::Number(*i as f64),
        Value::F32(v) => LuaValue::Number(f64::from(*v)),
        Value::F64(v) => LuaValue::Number(*v),
        Value::String(s) => LuaValue::String(lua.create_string(s)?),
        Value::Tuple(items) if items.len() == 1 => to_lua(lua, &items[0])?,
        Value::List(items) | Value::Tuple(items) => {
            let table = lua.create_table_with_capacity(items.len(), 0)?;
            for item in items {
                table.raw_push(to_lua(lua, item)?)?;
            }
            LuaValue::Table(table)
        }
        Value::Struct(fields) => {
            let table = lua.create_table_with_capacity(0, fields.len())?;
            for (key, field) in fields {
                table.raw_set(key.as_str(), to_lua(lua, field)?)?;
            }
            LuaValue::Table(table)
        }
        Value::Map(entries) => {
            let table = lua.create_table()?;
            for (key, entry) in entries {
                table.raw_set(to_lua(lua, key)?, to_lua(lua, entry)?)?;
            }
            LuaValue::Table(table)
        }
        Value::Enum { variant, data } => match data.as_ref() {
            Value::Unit => LuaValue::String(lua.create_string(variant)?),
            other => {
                let table = lua.create_table()?;
                table.raw_set(variant.as_str(), to_lua(lua, other)?)?;
                LuaValue::Table(table)
            }
        },
        Value::Option(None) => LuaValue::Nil,
        Value::Option(Some(inner)) => to_lua(lua, inner)?,
    })
}

fn number(value: &LuaValue, path: &str) -> Result<f64, ConvertError> {
    match value {
        LuaValue::Number(n) => Ok(*n),
        #[expect(clippy::cast_precision_loss, reason = "Luau 정수 → 수")]
        LuaValue::Integer(i) => Ok(*i as f64),
        other => Err(fail(
            path,
            format!("number가 필요합니다 ({})", lua_kind(other)),
        )),
    }
}

fn table<'a>(value: &'a LuaValue, path: &str) -> Result<&'a Table, ConvertError> {
    match value {
        LuaValue::Table(t) => Ok(t),
        other => Err(fail(
            path,
            format!("테이블이 필요합니다 ({})", lua_kind(other)),
        )),
    }
}

fn lua_err(path: &str, error: &mlua::Error) -> ConvertError {
    fail(path, error.to_string())
}

fn wrong(path: &str, expected: &str, value: &LuaValue) -> ConvertError {
    fail(
        path,
        format!("{expected}이(가) 필요합니다 ({})", lua_kind(value)),
    )
}

/// Luau 배열 → 튜플 (빠진 칸은 `items`의 값 유지).
fn tuple_from_lua(value: &LuaValue, items: &[Value], path: &str) -> Result<Value, ConvertError> {
    let t = table(value, path)?;
    let mut out = Vec::with_capacity(items.len());
    for (i, item) in items.iter().enumerate() {
        let v: LuaValue = t.raw_get(i + 1).map_err(|e| lua_err(path, &e))?;
        out.push(if v.is_nil() {
            item.clone()
        } else {
            from_lua(&v, item, &join(path, &i.to_string()))?
        });
    }
    Ok(Value::Tuple(out))
}

/// Luau 배열 → 목록 (칸 모양은 `items`의 첫 칸을 따른다).
fn list_from_lua(value: &LuaValue, items: &[Value], path: &str) -> Result<Value, ConvertError> {
    let t = table(value, path)?;
    let mut out = Vec::new();
    for (i, v) in t.sequence_values::<LuaValue>().enumerate() {
        let v = v.map_err(|e| lua_err(path, &e))?;
        let item_path = join(path, &i.to_string());
        out.push(match items.first() {
            Some(item) => from_lua(&v, item, &item_path)?,
            None => infer(&v, &item_path)?,
        });
    }
    Ok(Value::List(out))
}

/// Luau 표 → 구조체 (빠진 필드는 `fields`의 값 유지).
fn struct_from_lua(
    value: &LuaValue,
    fields: &[(String, Value)],
    path: &str,
) -> Result<Value, ConvertError> {
    let t = table(value, path)?;
    let mut out = Vec::with_capacity(fields.len());
    for (key, field) in fields {
        let v: LuaValue = t.raw_get(key.as_str()).map_err(|e| lua_err(path, &e))?;
        let converted = match (&v, field) {
            (LuaValue::Nil, Value::Option(_)) => Value::Option(None),
            (LuaValue::Nil, _) => field.clone(),
            _ => from_lua(&v, field, &join(path, key))?,
        };
        out.push((key.clone(), converted));
    }
    Ok(Value::Struct(out))
}

/// Luau 문자열(`"Idle"`)이나 `{ Variant = 데이터 }` 표 → enum 값.
fn enum_from_lua(
    value: &LuaValue,
    variant: &str,
    data: &Value,
    path: &str,
) -> Result<Value, ConvertError> {
    match value {
        LuaValue::String(s) => Ok(Value::Enum {
            variant: s.to_string_lossy(),
            data: Box::new(Value::Unit),
        }),
        LuaValue::Table(t) => {
            let mut pairs = t.pairs::<String, LuaValue>();
            let Some(pair) = pairs.next() else {
                return Err(fail(
                    path,
                    "enum 테이블이 비었습니다 ({ Variant = 데이터 })",
                ));
            };
            let (name, inner) = pair.map_err(|e| lua_err(path, &e))?;
            let inner_path = join(path, &name);
            let data = if name == variant {
                from_lua(&inner, data, &inner_path)?
            } else {
                infer(&inner, &inner_path)?
            };
            Ok(Value::Enum {
                variant: name,
                data: Box::new(data),
            })
        }
        other => Err(wrong(
            path,
            "enum(문자열 \"Idle\" 또는 { Variant = 데이터 })",
            other,
        )),
    }
}

/// Luau 값 → `Value`. `template`(현재 값 또는 기본값)의 모양을 따르고, 없는 필드는 유지한다.
///
/// # Errors
/// 모양이 틀리면 필드 경로와 원인.
pub fn from_lua(value: &LuaValue, template: &Value, path: &str) -> Result<Value, ConvertError> {
    Ok(match template {
        Value::Unit => Value::Unit,
        Value::Bool(_) => match value {
            LuaValue::Boolean(b) => Value::Bool(*b),
            other => return Err(wrong(path, "boolean", other)),
        },
        Value::Int(_) => {
            let n = number(value, path)?;
            if n.fract() != 0.0 || !n.is_finite() {
                return Err(fail(path, format!("정수가 필요합니다 ({n})")));
            }
            #[expect(clippy::cast_possible_truncation, reason = "위에서 정수임을 확인")]
            Value::Int(n as i128)
        }
        #[expect(clippy::cast_possible_truncation, reason = "f32 필드: 가장 가까운 f32")]
        Value::F32(_) => Value::F32(number(value, path)? as f32),
        Value::F64(_) => Value::F64(number(value, path)?),
        Value::String(_) => match value {
            LuaValue::String(s) => Value::String(s.to_string_lossy()),
            other => return Err(wrong(path, "string", other)),
        },
        Value::Tuple(items) if items.len() == 1 => {
            Value::Tuple(vec![from_lua(value, &items[0], path)?])
        }
        Value::Tuple(items) => tuple_from_lua(value, items, path)?,
        Value::List(items) => list_from_lua(value, items, path)?,
        Value::Struct(fields) => struct_from_lua(value, fields, path)?,
        Value::Map(_) => infer(value, path)?,
        Value::Enum { variant, data } => enum_from_lua(value, variant, data, path)?,
        Value::Option(inner) => match (value, inner) {
            (LuaValue::Nil, _) => Value::Option(None),
            (v, Some(inner)) => Value::Option(Some(Box::new(from_lua(v, inner, path)?))),
            (v, None) => Value::Option(Some(Box::new(infer(v, path)?))),
        },
    })
}

/// 틀 없이 바꾼다 (수는 f64, 배열은 리스트, 테이블은 구조체).
///
/// # Errors
/// 함수 등 값으로 바꿀 수 없는 것이 들어 있으면.
pub fn infer(value: &LuaValue, path: &str) -> Result<Value, ConvertError> {
    Ok(match value {
        LuaValue::Nil => Value::Option(None),
        LuaValue::Boolean(b) => Value::Bool(*b),
        LuaValue::Integer(i) => Value::Int(i128::from(*i)),
        LuaValue::Number(n) => Value::F64(*n),
        LuaValue::String(s) => Value::String(s.to_string_lossy()),
        LuaValue::Table(t) => {
            if t.raw_len() > 0 {
                let mut items = Vec::new();
                for (i, v) in t.sequence_values::<LuaValue>().enumerate() {
                    let v = v.map_err(|e| lua_err(path, &e))?;
                    items.push(infer(&v, &join(path, &i.to_string()))?);
                }
                Value::List(items)
            } else {
                let mut fields = Vec::new();
                for pair in t.pairs::<String, LuaValue>() {
                    let (k, v) = pair.map_err(|e| lua_err(path, &e))?;
                    let field_path = join(path, &k);
                    fields.push((k, infer(&v, &field_path)?));
                }
                fields.sort_by(|a, b| a.0.cmp(&b.0));
                Value::Struct(fields)
            }
        }
        other => {
            return Err(fail(
                path,
                format!("{}은(는) 값으로 저장할 수 없습니다", lua_kind(other)),
            ));
        }
    })
}

/// 결과를 JSON으로 (`script.eval` 응답). 함수 등 값이 아닌 것은 `"<function>"`.
#[must_use]
pub fn to_json(value: &LuaValue) -> serde_json::Value {
    match infer(value, "") {
        Ok(Value::Option(None)) => serde_json::Value::Null,
        Ok(v) => engine_reflect::json::to_json_untyped(&v),
        Err(_) => serde_json::Value::String(format!("<{}>", lua_kind(value))),
    }
}
