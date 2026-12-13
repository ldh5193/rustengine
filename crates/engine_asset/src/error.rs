//! 에셋을 읽지 못한 까닭.

use std::path::PathBuf;

use engine_reflect::{ReflectError, ron};

/// 에셋 색인·`.meta`·원본 파일을 읽다가 난 실패.
#[derive(Debug, thiserror::Error)]
pub enum AssetError {
    /// 색인에 없는 에셋 번호.
    #[error("색인에 없는 에셋")]
    NotIndexed,
    /// 파일이나 폴더를 읽을 수 없다.
    #[error("{}: {source}", path.display())]
    Read {
        /// 읽으려던 경로.
        path: PathBuf,
        /// 운영체제가 알려 준 원인.
        source: std::io::Error,
    },
    /// PNG가 아니거나 손상됐다.
    #[error("{0}")]
    Png(#[from] png::DecodingError),
    /// 풀어 놓을 버퍼 크기를 셀 수 없다.
    #[error("이미지가 너무 큽니다")]
    ImageTooLarge,
    /// 팔레트 이미지를 색으로 바꾸지 못했다.
    #[error("팔레트 변환 실패")]
    Palette,
    /// `.meta` 문법 오류.
    #[error("{0}")]
    MetaSyntax(#[from] ron::ParseError),
    /// `.meta` 필드의 타입이 맞지 않는다.
    #[error("{0}")]
    MetaField(#[from] ReflectError),
    /// `.meta`에 `uid`가 없다.
    #[error("uid가 없습니다")]
    MissingUid,
}

impl AssetError {
    pub(crate) fn read(path: &std::path::Path, source: std::io::Error) -> Self {
        Self::Read {
            path: path.to_owned(),
            source,
        }
    }
}
