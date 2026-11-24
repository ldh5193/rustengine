use crate::Value;

/// 값 트리 → 타입 변환 실패.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ReflectError {
    /// 값의 종류가 기대와 다름.
    #[error("{path}{expected}을(를) 기대했지만 {found}이(가) 왔습니다")]
    Mismatch {
        /// 기대한 종류.
        expected: &'static str,
        /// 실제 종류.
        found: &'static str,
        /// 필드 경로 (`stats.max: `).
        path: String,
    },
    /// 필수 필드가 없음.
    #[error("{type_name}의 필드 `{field}`가 없습니다")]
    MissingField {
        /// 타입 이름.
        type_name: &'static str,
        /// 필드 이름.
        field: &'static str,
    },
    /// 타입에 없는 필드 이름.
    #[error("`{type_name}`에 `{field}` 필드가 없습니다 (있는 필드: {expected})")]
    UnknownField {
        /// 타입 이름.
        type_name: &'static str,
        /// 받은 필드 이름.
        field: String,
        /// 쓸 수 있는 필드 목록.
        expected: String,
    },
    /// 알 수 없는 enum 변형.
    #[error("{type_name}에 `{variant}` 변형이 없습니다")]
    UnknownVariant {
        /// 타입 이름.
        type_name: &'static str,
        /// 받은 변형 이름.
        variant: String,
    },
    /// 숫자가 타입 범위를 벗어남.
    #[error("{value}은(는) {type_name} 범위를 벗어납니다")]
    OutOfRange {
        /// 타입 이름.
        type_name: &'static str,
        /// 받은 값.
        value: String,
    },
    /// 튜플·배열 길이가 다름.
    #[error("길이 {expected}을(를) 기대했지만 {found}입니다")]
    Length {
        /// 기대한 길이.
        expected: usize,
        /// 실제 길이.
        found: usize,
    },
}

impl ReflectError {
    /// 종류 불일치 에러를 만든다.
    #[must_use]
    pub fn mismatch(expected: &'static str, found: &Value) -> Self {
        Self::Mismatch {
            expected,
            found: found.kind(),
            path: String::new(),
        }
    }

    /// 에러 위치에 필드 이름을 덧붙인다 (안쪽부터 바깥으로: `max: ` → `stats.max: `).
    #[must_use]
    pub fn at(self, segment: &str) -> Self {
        match self {
            Self::Mismatch {
                expected,
                found,
                path,
            } => {
                let path = if path.is_empty() {
                    format!("{segment}: ")
                } else {
                    format!("{segment}.{path}")
                };
                Self::Mismatch {
                    expected,
                    found,
                    path,
                }
            }
            other => other,
        }
    }
}
