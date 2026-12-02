//! 프로파일링 계측 지점 `profile_scope!`.

/// 현재 블록 끝까지를 프로파일 구간으로 기록한다 (`profiling` 기능이 없으면 코드 없음).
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

/// 현재 블록 끝까지를 프로파일 구간으로 기록한다 (`profiling` 기능이 없으면 코드 없음).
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
