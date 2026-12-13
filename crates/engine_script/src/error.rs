//! 스크립트를 읽거나 실행하지 못한 까닭.

use engine_asset::AssetError;

/// 스크립트 실행기·타입 정의·값 변환에서 난 실패.
#[derive(Debug, thiserror::Error)]
pub enum ScriptError {
    /// 원본 파일을 읽을 수 없다.
    #[error("{0}")]
    Asset(#[from] AssetError),
    /// 월드에 타입 레지스트리가 없다.
    #[error("TypeRegistry가 없습니다")]
    NoRegistry,
    /// 파일을 쓸 수 없다.
    #[error("{0}")]
    Write(#[from] std::io::Error),
    /// Luau 컴파일·실행 오류 (`경로:줄: 원인`).
    #[error("{0}")]
    Lua(String),
    /// 스크립트가 모듈 표를 돌려주지 않았다.
    #[error("{path}: 스크립트는 모듈 표를 돌려줘야 합니다 (`return Module`), 받은 값: {kind}")]
    NotModule {
        /// 스크립트 경로.
        path: String,
        /// 돌려준 값의 종류.
        kind: String,
    },
    /// 표가 한도보다 깊게 중첩됐다.
    #[error("표가 너무 깊게 중첩됨")]
    TooDeep,
    /// 표의 키가 문자열이 아니다.
    #[error("표의 키는 문자열이어야 합니다")]
    KeyNotString,
    /// 확장 함수로 넘길 수 없는 값의 종류.
    #[error("넘길 수 없는 값: {0}")]
    Unsupported(&'static str),
}

impl From<mlua::Error> for ScriptError {
    fn from(error: mlua::Error) -> Self {
        Self::Lua(error.to_string())
    }
}
