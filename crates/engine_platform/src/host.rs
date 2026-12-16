//! 실행 환경: 사용자별 데이터 폴더, 운영체제 정보, 사용자에게 보이는 오류 알림.

use std::path::{Path, PathBuf};

/// 환경 변수의 폴더 (비어 있으면 `None`).
fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// 운영체제가 정한 사용자별 앱 데이터 폴더 아래의 `app` 폴더.
///
/// Windows `%LOCALAPPDATA%`, macOS `~/Library/Application Support`, 그 밖 `$XDG_DATA_HOME` 또는 `~/.local/share`.
#[must_use]
pub fn user_data_dir(app: &str) -> Option<PathBuf> {
    let base = if cfg!(windows) {
        env_dir("LOCALAPPDATA").or_else(|| env_dir("APPDATA"))
    } else if cfg!(target_os = "macos") {
        env_dir("HOME").map(|h| h.join("Library").join("Application Support"))
    } else {
        env_dir("XDG_DATA_HOME").or_else(|| env_dir("HOME").map(|h| h.join(".local").join("share")))
    };
    base.map(|b| b.join(app))
}

/// 폴더를 만들고 그 안에 파일을 쓸 수 있는지.
#[must_use]
pub fn writable_dir(dir: &Path) -> bool {
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    let probe = dir.join(format!(".write-test-{}", std::process::id()));
    let ok = std::fs::write(&probe, b"").is_ok();
    let _ = std::fs::remove_file(&probe);
    ok
}

/// 실행 파일 이름 (확장자 제외).
#[must_use]
pub fn exe_name() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    Some(exe.file_stem()?.to_string_lossy().into_owned())
}

/// 명령을 돌려 표준 출력의 첫 비어 있지 않은 줄을 얻는다.
#[cfg(not(target_arch = "wasm32"))]
fn first_line(program: &str, args: &[&str]) -> Option<String> {
    let output = std::process::Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(str::to_owned)
}

/// 운영체제 이름·버전·CPU 구조 (예: `Microsoft Windows [Version 10.0.26100.1] x86_64`).
#[must_use]
pub fn describe_os() -> String {
    #[cfg(not(target_arch = "wasm32"))]
    let version = if cfg!(windows) {
        first_line("cmd", &["/C", "ver"])
    } else if cfg!(target_os = "macos") {
        first_line("sw_vers", &["-productVersion"]).map(|v| format!("macOS {v}"))
    } else {
        first_line("uname", &["-sr"])
    };
    #[cfg(target_arch = "wasm32")]
    let version: Option<String> = None;
    format!(
        "{} {}",
        version.unwrap_or_else(|| std::env::consts::OS.to_owned()),
        std::env::consts::ARCH
    )
}

/// 사용자에게 오류를 알린다: Windows는 메시지 상자(닫을 때까지 기다림), 그 밖은 표준 오류.
pub fn error_dialog(title: &str, text: &str) {
    #[cfg(windows)]
    message_box::show(title, text);
    #[cfg(not(windows))]
    {
        use std::io::Write;
        let _ = writeln!(crate::console::writer(), "{title}: {text}");
    }
}

#[cfg(windows)]
#[expect(
    unsafe_code,
    reason = "Win32 MessageBoxW 호출: NUL로 끝나는 UTF-16 버퍼를 호출 동안 살려 둔 채 넘긴다"
)]
mod message_box {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16()
            .filter(|&c| c != 0)
            .chain(std::iter::once(0))
            .collect()
    }

    pub(super) fn show(title: &str, text: &str) {
        let (title, text) = (wide(title), wide(text));
        // SAFETY: 두 버퍼는 NUL로 끝나고 호출이 끝날 때까지 살아 있다. 부모 창은 없다(null).
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                text.as_ptr(),
                title.as_ptr(),
                MB_OK | MB_ICONERROR,
            );
        }
    }
}
