//! 소리를 재생하지 못한 까닭.

use std::path::PathBuf;

/// 소리 에셋 읽기·믹서 트랙·재생에서 난 실패.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AudioError {
    /// 참조가 가리키는 소리 에셋이 없다.
    #[error("소리 에셋을 찾을 수 없습니다: {0}")]
    NotFound(String),
    /// 원본 파일을 읽을 수 없다.
    #[error("{0}")]
    Read(String),
    /// 소리 파일을 풀 수 없다.
    #[error("{}: 소리를 읽을 수 없습니다: {message}", path.display())]
    Decode {
        /// 소리 파일.
        path: PathBuf,
        /// 디코더가 알려 준 원인.
        message: String,
    },
    /// 렌더러 잠금을 잡을 수 없다.
    #[error("렌더러 잠금 실패")]
    RendererLock,
    /// 출력 잠금을 잡을 수 없다.
    #[error("오디오 출력 잠금 실패")]
    OutputLock,
    /// 버스 트랙을 만들 수 없다.
    #[error("버스 트랙: {0}")]
    BusTrack(String),
    /// 만든 버스 트랙을 찾을 수 없다.
    #[error("버스 트랙 없음")]
    NoBusTrack,
    /// 공간 트랙을 만들 수 없다.
    #[error("공간 트랙: {0}")]
    SpatialTrack(String),
    /// 재생을 시작할 수 없다.
    #[error("재생: {0}")]
    Play(String),
}
