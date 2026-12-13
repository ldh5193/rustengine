//! 파티클 효과를 읽지 못한 까닭.

use engine_asset::AssetError;
use engine_reflect::{ReflectError, ron};

/// `*.particle.ron`을 읽다가 난 실패.
#[derive(Debug, thiserror::Error)]
pub enum ParticleError {
    /// 원본 파일을 읽을 수 없다.
    #[error("{0}")]
    Asset(#[from] AssetError),
    /// RON 문법 오류.
    #[error("{0}")]
    Syntax(#[from] ron::ParseError),
    /// 필드의 타입이 맞지 않는다.
    #[error("{0}")]
    Field(#[from] ReflectError),
    /// 내용 검사에서 나온 문제 목록.
    #[error("{}", .0.join("; "))]
    Invalid(Vec<String>),
}
