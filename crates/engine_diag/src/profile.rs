//! 프로파일링 계측 지점 — UE의 `TRACE_CPUPROFILER_EVENT_SCOPE` / `SCOPE_CYCLE_COUNTER` 대응.
//!
//! ```ignore
//! fn move_bullets(world: &mut World) {
//!     engine_diag::profile_scope!("move_bullets");
//!     // ...
//! }
//! ```
//!
//! | 빌드 | `profile_scope!`가 만드는 코드 | 비용 |
//! |---|---|---|
//! | 기본 | **아무것도 없음** | 0 |
//! | `--features profiling` | `tracing` 스팬 (target `profile`) → 프로파일러 레이어(Tracy 등)가 수집 | 스팬당 수십~수백 ns |
//!
//! 로그용 `trace_span!`을 계측에 쓰지 않는 이유: 꺼져 있어도 호출 지점 검사가 남고, 로그 필터를
//! `trace`로 올리면 측정 대상보다 계측 비용이 커진다 (M0 측정: 프레임당 155ns → 4,269ns).

/// 현재 블록이 끝날 때까지를 하나의 프로파일 구간으로 기록한다.
/// `profiling` 기능이 꺼져 있으면 아무 코드도 만들지 않는다.
#[cfg(feature = "profiling")]
#[macro_export]
macro_rules! profile_scope {
    ($name:expr) => {
        let _profile_guard =
            $crate::__tracing::info_span!(target: "profile", "scope", name = $name).entered();
    };
    ($name:expr, $($field:tt)+) => {
        let _profile_guard =
            $crate::__tracing::info_span!(target: "profile", "scope", name = $name, $($field)+)
                .entered();
    };
}

/// 현재 블록이 끝날 때까지를 하나의 프로파일 구간으로 기록한다.
/// `profiling` 기능이 꺼져 있으면 아무 코드도 만들지 않는다.
#[cfg(not(feature = "profiling"))]
#[macro_export]
macro_rules! profile_scope {
    ($($anything:tt)*) => {};
}

/// 이 빌드에 프로파일링 계측이 들어 있는지.
#[must_use]
pub const fn enabled() -> bool {
    cfg!(feature = "profiling")
}
