//! 기본 타입의 `Reflect` 구현.

use std::any::type_name;

use crate::{Reflect, ReflectError, TypeInfo, TypeKind, Value};

fn primitive_info<T>(name: &'static str) -> TypeInfo {
    TypeInfo {
        name,
        type_path: type_name::<T>(),
        docs: "",
        kind: TypeKind::Primitive,
    }
}

impl Reflect for bool {
    fn type_info() -> TypeInfo {
        primitive_info::<Self>("bool")
    }
    fn to_value(&self) -> Value {
        Value::Bool(*self)
    }
    fn from_value(value: &Value) -> Result<Self, ReflectError> {
        match value {
            Value::Bool(b) => Ok(*b),
            other => Err(ReflectError::mismatch("bool", other)),
        }
    }
}

macro_rules! reflect_int {
    ($($ty:ident),+) => {$(
        impl Reflect for $ty {
            fn type_info() -> TypeInfo {
                primitive_info::<Self>(stringify!($ty))
            }
            fn to_value(&self) -> Value {
                Value::Int(i128::from(*self))
            }
            fn from_value(value: &Value) -> Result<Self, ReflectError> {
                let int = match value {
                    Value::Int(i) => *i,
                    // 정수 값의 실수(`3.0`)도 받는다: Luau 수·타입 없는 JSON처럼 틀 없이 만든 값은 모두 실수다
                    Value::F64(v) => integral(*v).ok_or_else(|| ReflectError::mismatch("정수", value))?,
                    Value::F32(v) => integral(f64::from(*v))
                        .ok_or_else(|| ReflectError::mismatch("정수", value))?,
                    other => return Err(ReflectError::mismatch("정수", other)),
                };
                $ty::try_from(int).map_err(|_| ReflectError::OutOfRange {
                    type_name: stringify!($ty),
                    value: int.to_string(),
                })
            }
        }
    )+};
}

/// 소수부가 없는 유한한 실수면 그 정수 (i64·u64 범위 밖은 `None` — 그 크기의 실수는 이미 정확하지 않다).
#[expect(
    clippy::cast_possible_truncation,
    reason = "소수부가 없고 범위 안임을 확인한 뒤 변환"
)]
fn integral(v: f64) -> Option<i128> {
    // 2^64 = 18446744073709551616, -2^63
    const MAX: f64 = 18_446_744_073_709_551_616.0;
    const MIN: f64 = -9_223_372_036_854_775_808.0;
    (v.is_finite() && v.fract() == 0.0 && (MIN..MAX).contains(&v)).then_some(v as i128)
}

reflect_int!(i8, i16, i32, i64, u8, u16, u32, u64);

impl Reflect for f32 {
    fn type_info() -> TypeInfo {
        primitive_info::<Self>("f32")
    }
    fn to_value(&self) -> Value {
        Value::F32(*self)
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        reason = "텍스트의 실수·정수를 f32 필드로 읽을 때 가장 가까운 f32로 맞추는 것이 의도"
    )]
    fn from_value(value: &Value) -> Result<Self, ReflectError> {
        match value {
            Value::F32(v) => Ok(*v),
            Value::F64(v) => Ok(*v as f32),
            Value::Int(i) => Ok(*i as f32),
            other => Err(ReflectError::mismatch("실수", other)),
        }
    }
}

impl Reflect for f64 {
    fn type_info() -> TypeInfo {
        primitive_info::<Self>("f64")
    }
    fn to_value(&self) -> Value {
        Value::F64(*self)
    }
    #[expect(
        clippy::cast_precision_loss,
        reason = "텍스트의 정수를 f64 필드로 읽을 때 가장 가까운 f64로 맞추는 것이 의도"
    )]
    fn from_value(value: &Value) -> Result<Self, ReflectError> {
        match value {
            Value::F64(v) => Ok(*v),
            Value::F32(v) => Ok(Self::from(*v)),
            Value::Int(i) => Ok(*i as f64),
            other => Err(ReflectError::mismatch("실수", other)),
        }
    }
}

impl Reflect for String {
    fn type_info() -> TypeInfo {
        primitive_info::<Self>("String")
    }
    fn to_value(&self) -> Value {
        Value::String(self.clone())
    }
    fn from_value(value: &Value) -> Result<Self, ReflectError> {
        match value {
            Value::String(s) => Ok(s.clone()),
            other => Err(ReflectError::mismatch("문자열", other)),
        }
    }
}

impl<T: Reflect> Reflect for Vec<T> {
    fn type_info() -> TypeInfo {
        TypeInfo {
            name: "Vec",
            type_path: type_name::<Self>(),
            docs: "",
            kind: TypeKind::List(T::type_info),
        }
    }
    fn to_value(&self) -> Value {
        Value::List(self.iter().map(Reflect::to_value).collect())
    }
    fn from_value(value: &Value) -> Result<Self, ReflectError> {
        match value {
            Value::List(items) | Value::Tuple(items) => items
                .iter()
                .enumerate()
                .map(|(i, v)| T::from_value(v).map_err(|e| e.at(&i.to_string())))
                .collect(),
            other => Err(ReflectError::mismatch("리스트 [..]", other)),
        }
    }
}

impl<T: Reflect, const N: usize> Reflect for [T; N] {
    fn type_info() -> TypeInfo {
        TypeInfo {
            name: "array",
            type_path: type_name::<Self>(),
            docs: "",
            kind: TypeKind::List(T::type_info),
        }
    }
    fn to_value(&self) -> Value {
        Value::Tuple(self.iter().map(Reflect::to_value).collect())
    }
    fn from_value(value: &Value) -> Result<Self, ReflectError> {
        let items = Vec::<T>::from_value(value)?;
        let found = items.len();
        items
            .try_into()
            .map_err(|_| ReflectError::Length { expected: N, found })
    }
}

impl<T: Reflect> Reflect for Option<T> {
    fn type_info() -> TypeInfo {
        TypeInfo {
            name: "Option",
            type_path: type_name::<Self>(),
            docs: "",
            kind: TypeKind::Option(T::type_info),
        }
    }
    fn to_value(&self) -> Value {
        Value::Option(self.as_ref().map(|v| Box::new(v.to_value())))
    }
    fn from_value(value: &Value) -> Result<Self, ReflectError> {
        match value {
            Value::Option(None) => Ok(None),
            Value::Option(Some(inner)) => T::from_value(inner).map(Some),
            // `Some(` 없이 값만 적어도 받아 준다.
            other => T::from_value(other).map(Some),
        }
    }
}
