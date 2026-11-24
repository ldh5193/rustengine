//! 리플렉션: 실행 중에 타입의 모양(필드 이름·타입·문서)을 알고, 값을 범용 [`Value`] 트리로 오가게 한다.
//!
//! UE 대응: UHT가 생성하는 `UClass`/`FProperty` 메타데이터 + `FArchive` 직렬화.
//! `#[derive(Reflect)]` 한 줄이 UHT 역할을 한다 (설계 §4.2).
//!
//! ```text
//! #[derive(Reflect)] struct Health { current: f32, max: f32 }
//!
//!   Health::type_info()      → 이름 "Health", 필드 [current: f32, max: f32], 문서 주석
//!   health.to_value()        → Value::Struct([("current", F32(100.0)), ("max", F32(100.0))])
//!   ron::to_string(&value)   → "(current: 100.0, max: 100.0)"
//!   Health::from_value(&v)   → Health { .. }
//! ```
//!
//! 이 `Value` 트리 하나로 씬 저장(RON), 스키마 내보내기, 인스펙터, AI의 필드 수정(M2),
//! Luau 바인딩(M5)을 모두 처리한다.

mod error;
mod glam_impls;
mod impls;
mod info;
pub mod json;
pub mod ron;
mod value;

pub use engine_macros::Reflect;
pub use error::ReflectError;
pub use info::{FieldInfo, TypeInfo, TypeKind, VariantInfo, VariantKind};
pub use value::Value;

/// 리플렉션 가능한 타입. `#[derive(Reflect)]`로 구현한다.
pub trait Reflect: Send + Sync + 'static {
    /// 타입 정보 (이름, 필드, 문서 주석).
    fn type_info() -> TypeInfo
    where
        Self: Sized;

    /// 값을 범용 값 트리로 바꾼다.
    fn to_value(&self) -> Value;

    /// 값 트리에서 만든다. 필드가 빠졌거나 타입이 다르면 에러.
    ///
    /// # Errors
    /// 값의 모양이 타입과 맞지 않으면 [`ReflectError`].
    fn from_value(value: &Value) -> Result<Self, ReflectError>
    where
        Self: Sized;
}

#[doc(hidden)]
pub mod __private {
    //! derive 매크로가 생성한 코드가 쓰는 도우미. 직접 쓰지 않는다.

    use crate::{Reflect, ReflectError, Value};

    /// 구조체 값(이름 있는 형식 `Name(a: 1)` 포함)에서 필드 목록을 꺼낸다.
    ///
    /// # Errors
    /// 구조체 모양이 아니면 에러.
    pub fn struct_fields<'v>(
        value: &'v Value,
        type_name: &'static str,
    ) -> Result<&'v [(String, Value)], ReflectError> {
        match value {
            Value::Struct(fields) => Ok(fields),
            Value::Unit => Ok(&[]),
            Value::Enum { variant, data } if variant == type_name => struct_fields(data, type_name),
            other => Err(ReflectError::mismatch("구조체 (a: 1, ..)", other)),
        }
    }

    /// 튜플 값(`(1, 2)`, `Name(1, 2)`)에서 요소 목록을 꺼낸다.
    ///
    /// # Errors
    /// 튜플 모양이 아니거나 길이가 다르면 에러.
    pub fn tuple_items<'v>(
        value: &'v Value,
        type_name: &'static str,
        len: usize,
    ) -> Result<&'v [Value], ReflectError> {
        let items: &[Value] = match value {
            Value::Tuple(items) => items,
            Value::Unit => &[],
            Value::Enum { variant, data } if variant == type_name => {
                return tuple_items(data, type_name, len);
            }
            // 길이 1 튜플 구조체는 괄호 없이 값만 적어도 받아 준다: "Player" == ("Player")
            other if len == 1 => std::slice::from_ref(other),
            other => return Err(ReflectError::mismatch("튜플 (a, b, ..)", other)),
        };
        if items.len() == len {
            Ok(items)
        } else {
            Err(ReflectError::Length {
                expected: len,
                found: items.len(),
            })
        }
    }

    /// 필드 하나를 이름으로 찾아 변환한다.
    ///
    /// # Errors
    /// 필드가 없거나 변환에 실패하면 에러 (필드 이름이 에러 경로에 붙는다).
    pub fn field<T: Reflect>(
        fields: &[(String, Value)],
        name: &'static str,
        type_name: &'static str,
    ) -> Result<T, ReflectError> {
        let Some((_, value)) = fields.iter().find(|(key, _)| key == name) else {
            return Err(ReflectError::MissingField {
                type_name,
                field: name,
            });
        };
        T::from_value(value).map_err(|e| e.at(name))
    }

    /// 튜플 요소 하나를 변환한다.
    ///
    /// # Errors
    /// 변환에 실패하면 에러 (요소 번호가 에러 경로에 붙는다).
    pub fn item<T: Reflect>(items: &[Value], index: usize) -> Result<T, ReflectError> {
        match items.get(index) {
            Some(value) => T::from_value(value).map_err(|e| e.at(&index.to_string())),
            None => Err(ReflectError::Length {
                expected: index + 1,
                found: items.len(),
            }),
        }
    }

    /// enum 값에서 (변형 이름, 데이터)를 꺼낸다.
    ///
    /// # Errors
    /// enum 모양이 아니면 에러.
    pub fn enum_parts(value: &Value) -> Result<(&str, &Value), ReflectError> {
        match value {
            Value::Enum { variant, data } => Ok((variant, data)),
            // 데이터 없는 변형을 문자열로 적은 경우도 받아 준다: "Idle"
            Value::String(variant) => Ok((variant, &Value::Unit)),
            other => Err(ReflectError::mismatch(
                "enum 변형 (Idle, Move(1.0) ..)",
                other,
            )),
        }
    }
}

#[cfg(test)]
mod tests;
