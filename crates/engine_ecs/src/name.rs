//! 사람이 읽는 엔티티 이름. 사람·AI가 엔티티를 안정적으로 지목하는 수단 (설계 §4.1).
//!
//! UE 대응: 액터 라벨(`GetActorLabel`). `Entity` 번호는 실행마다 바뀌지만 이름은 씬 파일에 남는다.

use engine_reflect::Reflect;

use crate::Component;

/// 엔티티 이름.
#[derive(Component, Reflect, Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Name(pub String);

impl Name {
    /// 이름을 만든다.
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self(name.into())
    }

    /// 이름 문자열.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
