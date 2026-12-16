//! 크래시 리포트: 패닉 시 원인·위치·백트레이스·직전 로그를 JSON 파일로 남긴다.

use std::backtrace::Backtrace;
use std::panic::PanicHookInfo;
use std::path::PathBuf;

use serde::Serialize;

use crate::log::LogRecord;

/// 크래시 리포트에 포함할 직전 로그 수.
const RECENT_LOGS_IN_REPORT: usize = 50;

#[derive(Serialize)]
struct CrashReport {
    kind: &'static str,
    frame: u64,
    unix_ms: u128,
    thread: String,
    message: String,
    location: Option<String>,
    backtrace: Vec<String>,
    recent_logs: Vec<LogRecord>,
}

fn panic_message(info: &PanicHookInfo<'_>) -> String {
    if let Some(s) = info.payload().downcast_ref::<&str>() {
        (*s).to_owned()
    } else if let Some(s) = info.payload().downcast_ref::<String>() {
        s.clone()
    } else {
        "(문자열이 아닌 패닉 값)".to_owned()
    }
}

/// 패닉 훅을 설치한다. 패닉이 나면 `dir/crash-<유닉스ms>.json`을 쓰고, 기존 훅(기본 메시지 출력)도 실행한다.
///
/// `notify`면 사용자에게도 메시지 상자로 알린다 (콘솔이 없는 출시용 창 빌드).
pub fn install_crash_handler(dir: PathBuf, notify: bool) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let report = CrashReport {
            kind: "panic",
            frame: crate::frame(),
            unix_ms: engine_platform::clock::unix_millis(),
            thread: std::thread::current()
                .name()
                .unwrap_or("<이름 없음>")
                .to_owned(),
            message: panic_message(info),
            location: info
                .location()
                .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column())),
            backtrace: Backtrace::force_capture()
                .to_string()
                .lines()
                .map(str::to_owned)
                .collect(),
            recent_logs: crate::recent_logs(RECENT_LOGS_IN_REPORT),
        };
        crate::log::flush_logs();
        let path = dir.join(format!("crash-{}.json", report.unix_ms));
        let written = serde_json::to_vec_pretty(&report)
            .map_err(std::io::Error::other)
            .and_then(|bytes| engine_platform::fs::write_output_file(&path, &bytes));
        match written {
            Ok(()) => tracing::error!(
                target: "engine::crash",
                path = %path.display(),
                frame = report.frame,
                "크래시 리포트를 저장했습니다"
            ),
            Err(e) => tracing::error!(
                target: "engine::crash",
                error = %e,
                "크래시 리포트 저장 실패"
            ),
        }
        crate::log::flush_logs();
        if notify {
            let title = engine_platform::host::exe_name().unwrap_or_default();
            engine_platform::host::error_dialog(
                &title,
                &format!(
                    "예기치 않은 오류로 종료합니다.\nThe program has to close because of an unexpected error.\n\n{}\n{}",
                    report.message,
                    path.display()
                ),
            );
        }
        previous(info);
    }));
}
