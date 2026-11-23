//! 범용 값 트리. RON의 데이터 모델과 1:1로 대응한다.

/// 리플렉션 값. 모든 `Reflect` 타입은 이 트리로 바뀌고 이 트리에서 만들어진다.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// `()`
    Unit,
    /// `true` / `false`
    Bool(bool),
    /// 정수. i64·u64를 모두 담도록 i128.
    Int(i128),
    /// 32비트 실수 (f32를 f64로 넓히면 `0.1`이 `0.10000000149..`로 출력되므로 따로 보관).
    F32(f32),
    /// 64비트 실수.
    F64(f64),
    /// 문자열.
    String(String),
    /// `[a, b, c]` — `Vec`, 배열.
    List(Vec<Value>),
    /// `(a, b)` — 튜플, 튜플 구조체.
    Tuple(Vec<Value>),
    /// `(name: a, other: b)` — 이름 있는 필드. 순서 = 선언 순서.
    Struct(Vec<(String, Value)>),
    /// `{ "key": value }` — 맵. 순서 = 작성 순서.
    Map(Vec<(Value, Value)>),
    /// enum 변형: `Idle`, `Move(1.0)`, `Move(x: 1.0)`. 이름 있는 구조체 `Health(current: 1)`도 이 모양으로 읽힌다.
    Enum {
        /// 변형(또는 타입) 이름.
        variant: String,
        /// 데이터: `Unit`(없음), `Tuple`, `Struct`.
        data: Box<Value>,
    },
    /// `None` / `Some(x)`.
    Option(Option<Box<Value>>),
}

impl Value {
    /// 사람이 읽는 종류 이름 (에러 메시지용).
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Unit => "()",
            Self::Bool(_) => "bool",
            Self::Int(_) => "정수",
            Self::F32(_) | Self::F64(_) => "실수",
            Self::String(_) => "문자열",
            Self::List(_) => "리스트 [..]",
            Self::Tuple(_) => "튜플 (..)",
            Self::Struct(_) => "구조체 (a: ..)",
            Self::Map(_) => "맵 {..}",
            Self::Enum { .. } => "enum 변형",
            Self::Option(_) => "Option",
        }
    }

    /// 구조체 필드를 이름으로 찾는다.
    #[must_use]
    pub fn field(&self, name: &str) -> Option<&Self> {
        match self {
            Self::Struct(fields) => fields.iter().find(|(k, _)| k == name).map(|(_, v)| v),
            Self::Enum { data, .. } => data.field(name),
            _ => None,
        }
    }

    /// 맵에서 문자열 키로 찾는다.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&Self> {
        match self {
            Self::Map(entries) => entries
                .iter()
                .find(|(k, _)| matches!(k, Self::String(s) if s == key))
                .map(|(_, v)| v),
            _ => None,
        }
    }

    /// 문자열이면 그 내용.
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s),
            _ => None,
        }
    }

    /// 정수면 그 값.
    #[must_use]
    pub fn as_int(&self) -> Option<i128> {
        match self {
            Self::Int(i) => Some(*i),
            _ => None,
        }
    }
}
