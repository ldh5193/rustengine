use std::fmt;

use engine_reflect::ReflectError;
use serde_json::{Value as Json, json};

use crate::CommandRegistry;

/// 안정적인 에러 코드. 도구·AI는 메시지가 아니라 이 코드로 분기한다.
pub mod codes {
    /// 없는 명령 이름.
    pub const UNKNOWN_COMMAND: &str = "UNKNOWN_COMMAND";
    /// 인자 모양·타입이 틀림.
    pub const INVALID_ARGS: &str = "INVALID_ARGS";
    /// 엔티티를 찾지 못함.
    pub const ENTITY_NOT_FOUND: &str = "ENTITY_NOT_FOUND";
    /// 같은 이름의 엔티티가 여럿.
    pub const AMBIGUOUS_ENTITY: &str = "AMBIGUOUS_ENTITY";
    /// 등록되지 않은 컴포넌트 이름.
    pub const UNKNOWN_COMPONENT: &str = "UNKNOWN_COMPONENT";
    /// 엔티티에 그 컴포넌트가 없음.
    pub const COMPONENT_MISSING: &str = "COMPONENT_MISSING";
    /// 필드 경로나 값이 컴포넌트 타입과 맞지 않음.
    pub const INVALID_VALUE: &str = "INVALID_VALUE";
    /// 이름 붙인 스냅숏이 없음.
    pub const SNAPSHOT_NOT_FOUND: &str = "SNAPSHOT_NOT_FOUND";
    /// 이 빌드에 없는 기능.
    pub const UNSUPPORTED: &str = "UNSUPPORTED";
    /// 이미 진행 중인 작업이 있음 (프로파일 캡처 등).
    pub const BUSY: &str = "BUSY";
    /// 파일 입출력 실패.
    pub const IO: &str = "IO";
    /// 엔진 내부 상태 이상 (필요한 리소스가 없음 등).
    pub const INTERNAL: &str = "INTERNAL";
}

/// 명령 실패: 코드 + 원인 + 해결 힌트.
#[derive(Debug, Clone, PartialEq)]
pub struct CommandError {
    /// 안정적인 코드 ([`codes`]).
    pub code: &'static str,
    /// 사람이 읽는 원인.
    pub message: String,
    /// 다음에 무엇을 하면 되는지.
    pub hint: Option<String>,
}

impl CommandError {
    /// 에러를 만든다.
    #[must_use]
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            hint: None,
        }
    }

    /// 힌트를 붙인다.
    #[must_use]
    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    /// 엔티티에 컴포넌트가 없다 (`COMPONENT_MISSING`).
    #[must_use]
    pub fn component_missing(entity: impl std::fmt::Display, component: &str) -> Self {
        Self::new(
            codes::COMPONENT_MISSING,
            format!("{entity}에 {component} 컴포넌트가 없습니다"),
        )
    }

    /// JSON 모양 (`{"code", "message", "hint"}`).
    #[must_use]
    pub fn to_json(&self) -> Json {
        json!({ "code": self.code, "message": self.message, "hint": self.hint })
    }

    pub(crate) fn invalid_args(command: &str, error: &ReflectError) -> Self {
        Self::new(codes::INVALID_ARGS, format!("{command}: {error}")).hint(format!(
            "cmd.describe {{\"name\": \"{command}\"}}로 인자 스키마를 확인하세요"
        ))
    }

    pub(crate) fn unknown_command(method: &str, registry: &CommandRegistry) -> Self {
        let prefix = method.split('.').next().unwrap_or(method);
        let similar: Vec<&str> = registry
            .iter()
            .map(crate::CommandEntry::name)
            .filter(|name| name.starts_with(prefix) || name.contains(method))
            .collect();
        let mut hint = "cmd.list로 전체 목록을 확인하세요".to_owned();
        if !similar.is_empty() {
            hint = format!("{hint}. 비슷한 명령: {}", similar.join(", "));
        }
        Self::new(
            codes::UNKNOWN_COMMAND,
            format!("`{method}` 명령이 없습니다"),
        )
        .hint(hint)
    }

    pub(crate) fn internal(message: impl Into<String>) -> Self {
        Self::new(codes::INTERNAL, message)
    }
}

impl fmt::Display for CommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)?;
        if let Some(hint) = &self.hint {
            write!(f, " (힌트: {hint})")?;
        }
        Ok(())
    }
}

impl std::error::Error for CommandError {}
