//! 기본값 생략(저장)과 기본값 채우기(로드) — 설계 §4.7.5 "기본값과 같은 필드는 생략" (Godot 방식).
//!
//! ```text
//! 기본값  (current: 100.0, max: 100.0)
//! 실제값  (current: 50.0,  max: 100.0)
//! 저장    (current: 50.0)                 ← strip_defaults
//! 로드    (current: 50.0) + 기본값 → (current: 50.0, max: 100.0)   ← fill_defaults
//! ```
//! 덕분에 컴포넌트에 새 필드를 추가해도 옛 씬 파일이 그대로 읽힌다 (새 필드 = 기본값).

use engine_reflect::Value;

fn struct_view(value: &Value) -> Option<&[(String, Value)]> {
    match value {
        Value::Struct(fields) => Some(fields),
        Value::Unit => Some(&[]),
        Value::Enum { data, .. } => match data.as_ref() {
            Value::Struct(fields) => Some(fields),
            _ => None,
        },
        _ => None,
    }
}

/// 기본값과 같은 필드를 뺀다. 구조체는 필드별로 재귀 비교한다.
#[must_use]
pub fn strip_defaults(value: &Value, default: &Value) -> Value {
    match (value, default) {
        (Value::Struct(fields), Value::Struct(defaults)) => Value::Struct(
            fields
                .iter()
                .filter_map(|(name, v)| match defaults.iter().find(|(d, _)| d == name) {
                    Some((_, d)) if d == v => None,
                    Some((_, d)) => Some((name.clone(), strip_defaults(v, d))),
                    None => Some((name.clone(), v.clone())),
                })
                .collect(),
        ),
        _ => value.clone(),
    }
}

/// 빠진 필드를 기본값으로 채운다. 기본값에 없는 필드는 `warnings`에 경로와 함께 기록하고 버린다.
#[must_use]
pub fn fill_defaults(
    default: &Value,
    given: &Value,
    path: &str,
    warnings: &mut Vec<String>,
) -> Value {
    let (Value::Struct(defaults), Some(fields)) = (default, struct_view(given)) else {
        return given.clone();
    };
    for (name, _) in fields {
        if !defaults.iter().any(|(d, _)| d == name) {
            warnings.push(format!("{path}.{name}: 알 수 없는 필드 (무시)"));
        }
    }
    Value::Struct(
        defaults
            .iter()
            .map(|(name, d)| {
                let value = match fields.iter().find(|(f, _)| f == name) {
                    Some((_, v)) => fill_defaults(d, v, &format!("{path}.{name}"), warnings),
                    None => d.clone(),
                };
                (name.clone(), value)
            })
            .collect(),
    )
}
