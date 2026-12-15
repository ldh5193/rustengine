//! 바깥 프로그램 열기: 외부 편집기(기본 VS Code)와 파일 탐색기.

use std::path::Path;
use std::process::{Command, Stdio};

/// 외부 편집기 명령의 기본값 (`{file}`·`{line}` 자리 표시).
pub const DEFAULT_EDITOR: &str = "code -g {file}:{line}";

/// 편집기 명령 틀을 프로그램과 인자로 푼다 (빈칸으로 나눈 뒤 자리 표시를 채운다).
#[must_use]
pub fn editor_args(template: &str, file: &Path, line: usize) -> Vec<String> {
    template
        .split_whitespace()
        .map(|part| {
            part.replace("{file}", &file.display().to_string())
                .replace("{line}", &line.to_string())
        })
        .collect()
}

/// 프로그램을 띄우고 기다리지 않는다. Windows에서는 `.cmd` 실행 파일도 찾도록 `cmd /C`로 띄운다.
fn launch(program: &str, args: &[String]) -> Result<(), String> {
    let mut command = if cfg!(windows) {
        let mut command = Command::new("cmd");
        command.args(["/C", program]);
        command
    } else {
        Command::new(program)
    };
    let spawned = command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    match spawned {
        Ok(mut child) => {
            let waiter = engine_platform::thread::spawn_named("editor-external", move || {
                let _ = child.wait();
            });
            waiter.map_err(|e| format!("`{program}` 대기 스레드 실패: {e}"))
        }
        Err(e) => Err(format!("`{program}` 실행 실패: {e}")),
    }
}

/// 외부 편집기로 파일이나 폴더를 연다.
///
/// # Errors
/// 명령이 비었거나 프로그램을 띄우지 못하면.
pub fn open_in_editor(template: &str, file: &Path, line: usize) -> Result<(), String> {
    let args = editor_args(template, file, line.max(1));
    let Some((program, rest)) = args.split_first() else {
        return Err("외부 편집기 명령이 비어 있습니다 (설정에서 정하세요)".to_owned());
    };
    launch(program, rest)
}

/// 파일 탐색기에서 파일을 보여 준다.
///
/// # Errors
/// 탐색기를 띄우지 못하면.
pub fn reveal(path: &Path) -> Result<(), String> {
    if cfg!(windows) {
        let shown = path.display().to_string().replace('/', "\\");
        Command::new("explorer")
            .arg(format!("/select,{shown}"))
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("탐색기 실행 실패: {e}"))
    } else {
        let folder = path.parent().unwrap_or(path).display().to_string();
        let program = if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        launch(program, &[folder])
    }
}
