//! 전역 프레임 번호. 모든 로그·크래시 리포트·스크린샷에 붙는다 (설계 §4.4).

use std::sync::atomic::{AtomicU64, Ordering};

static FRAME: AtomicU64 = AtomicU64::new(0);

/// 현재 프레임 번호를 기록한다. 게임 루프(`engine_app`)만 호출한다.
pub fn set_frame(frame: u64) {
    FRAME.store(frame, Ordering::Relaxed);
}

/// 현재 프레임 번호. 루프 시작 전은 0.
#[must_use]
pub fn frame() -> u64 {
    FRAME.load(Ordering::Relaxed)
}
