//! 단언 매크로 — UE의 `check` / `ensure` / `checkSlow` / `checkNoEntry` 대응 (코딩 표준 §4).
//!
//! | 매크로 | 실패 시 | UE |
//! |---|---|---|
//! | [`engine_check!`] | 에러 로그 → 패닉 → 크래시 리포트 (릴리스에서도 검사) | `check` |
//! | [`engine_ensure!`] | 호출 위치마다 **처음 한 번만** 에러 로그 + 백트레이스, 실행은 계속. `bool`을 돌려줌 | `ensure` |
//! | [`engine_debug_check!`] | 디버그 빌드에서만 `engine_check!` | `checkSlow` |
//! | [`engine_check_no_entry!`] | 도달하면 안 되는 곳. 항상 실패 | `checkNoEntry` |
//!
//! 엔진 코드에서 `panic!`·`unwrap`은 lint로 금지되어 있고, 패닉은 이 모듈 한 곳에서만 난다.

use std::backtrace::Backtrace;

/// `engine_check!` 실패 처리. 매크로 전용.
///
/// # Panics
/// 항상 패닉한다. 패닉 훅이 크래시 리포트를 남긴다.
#[doc(hidden)]
#[expect(
    clippy::panic,
    reason = "engine_check! 실패는 크래시 리포트를 남기는 엔진의 유일한 패닉 지점"
)]
#[cold]
#[track_caller]
pub fn check_failed(condition: &str, message: &str, file: &str, line: u32) -> ! {
    tracing::error!(target: "engine::check", condition, file, line, "check 실패: {message}");
    panic!("engine_check 실패: `{condition}` — {message} ({file}:{line})");
}

/// `engine_ensure!` 실패 처리. 매크로 전용.
#[doc(hidden)]
#[cold]
pub fn ensure_failed(condition: &str, message: &str, file: &str, line: u32) {
    let backtrace = Backtrace::force_capture();
    tracing::error!(
        target: "engine::ensure",
        condition,
        file,
        line,
        backtrace = %backtrace,
        "ensure 실패: {message}"
    );
}

/// 절대 깨지면 안 되는 불변식. 실패하면 크래시 리포트를 남기고 종료한다.
///
/// ```should_panic
/// let hp = -1;
/// engine_diag::engine_check!(hp >= 0, "체력은 음수일 수 없음: {hp}");
/// ```
#[macro_export]
macro_rules! engine_check {
    ($cond:expr, $($arg:tt)+) => {
        if !($cond) {
            $crate::check::check_failed(stringify!($cond), &format!($($arg)+), file!(), line!());
        }
    };
}

/// 이상하지만 계속 진행할 수 있는 상황. 처음 한 번만 에러를 남기고 조건 값을 돌려준다.
///
/// ```
/// fn spawn(count: u32) {
///     if !engine_diag::engine_ensure!(count < 10_000, "스폰 수가 비정상: {count}") {
///         return;
///     }
/// }
/// spawn(5);
/// ```
#[macro_export]
macro_rules! engine_ensure {
    ($cond:expr, $($arg:tt)+) => {{
        let ok: bool = $cond;
        if !ok {
            static FIRED: ::std::sync::atomic::AtomicBool = ::std::sync::atomic::AtomicBool::new(false);
            if !FIRED.swap(true, ::std::sync::atomic::Ordering::Relaxed) {
                $crate::check::ensure_failed(stringify!($cond), &format!($($arg)+), file!(), line!());
            }
        }
        ok
    }};
}

/// 디버그 빌드에서만 검사하는 `engine_check!`. 비싼 검사에 쓴다.
#[macro_export]
macro_rules! engine_debug_check {
    ($($arg:tt)+) => {
        if cfg!(debug_assertions) {
            $crate::engine_check!($($arg)+);
        }
    };
}

/// 도달하면 안 되는 코드 경로. 항상 실패하며 타입은 `!`.
#[macro_export]
macro_rules! engine_check_no_entry {
    ($($arg:tt)+) => {
        $crate::check::check_failed("no entry", &format!($($arg)+), file!(), line!())
    };
}

#[cfg(test)]
mod tests {
    #[test]
    fn ensure_returns_condition() {
        assert!(crate::engine_ensure!(1 + 1 == 2, "산수"));
        assert!(!crate::engine_ensure!(1 + 1 == 3, "의도된 실패"));
    }

    #[test]
    #[should_panic(expected = "engine_check 실패")]
    fn check_panics_on_failure() {
        let hp = -1;
        crate::engine_check!(hp >= 0, "체력 음수: {hp}");
    }
}
