//! 진단 계층: 구조화 로그, 프레임 번호, 크래시 리포트, 단언 매크로.

pub mod check;
pub mod crash;
pub mod frame;
pub mod log;
pub mod profile;

#[doc(hidden)]
pub use tracing as __tracing;

pub use crash::install_crash_handler;
pub use frame::{frame, set_frame};
pub use log::{LogConfig, LogRecord, flush_logs, init_logging, recent_logs};

/// 진단 계층 에러.
#[derive(Debug, thiserror::Error)]
pub enum DiagError {
    /// 로그 파일을 만들 수 없음.
    #[error("로그 파일을 만들 수 없습니다: {0}")]
    Io(#[from] std::io::Error),
    /// 로그 필터 문자열이 잘못됨.
    #[error("로그 필터가 잘못되었습니다: {0}")]
    Filter(String),
    /// 로깅이 이미 초기화됨 (프로세스당 한 번만 가능).
    #[error("로깅이 이미 초기화되었습니다")]
    AlreadyInitialized,
}
