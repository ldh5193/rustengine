//! 플랫폼 계층: OS에 의존하는 코드는 이 크레이트에만 둔다.
//!
//! UE 대응: HAL (`FPlatformMisc`, `FPlatformFileManager`). 다른 엔진 크레이트는
//! `std::fs`, `#[cfg(target_os = ...)]`, `std::thread::spawn`을 직접 쓰지 않고 이 크레이트를
//! 거친다 (코딩 표준 §10, `cargo xtask check`의 정책 검사가 강제).

pub mod fs {
    //! 개발용 출력 파일(로그, 크래시 리포트) 쓰기.
    //!
    //! 에셋 읽기는 여기가 아니라 M4의 `AssetReader`가 담당한다 (웹·모바일은 동기 파일 I/O가 없음).

    use std::fs::{self, File};
    use std::io;
    use std::path::Path;

    /// 쓰기용 출력 파일 핸들. 다른 크레이트는 `std::fs::File` 대신 이 이름을 쓴다.
    pub type OutputFile = File;

    fn ensure_parent(path: &Path) -> io::Result<()> {
        match path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => fs::create_dir_all(parent),
            _ => Ok(()),
        }
    }

    /// 부모 디렉터리를 만든 뒤 쓰기용 파일을 새로 만든다. 같은 이름의 파일은 덮어쓴다.
    ///
    /// # Errors
    /// 디렉터리나 파일을 만들 수 없으면 I/O 에러를 돌려준다.
    pub fn create_output_file(path: &Path) -> io::Result<OutputFile> {
        ensure_parent(path)?;
        File::create(path)
    }

    /// 텍스트 파일을 통째로 읽는다.
    /// (임시: M4부터 에셋은 비동기 `AssetReader`로 읽는다. 웹·Android에는 동기 파일 읽기가 없다.)
    ///
    /// # Errors
    /// 파일을 읽을 수 없거나 UTF-8이 아니면 I/O 에러.
    pub fn read_text(path: &Path) -> io::Result<String> {
        fs::read_to_string(path)
    }

    /// 부모 디렉터리를 만든 뒤 바이트를 파일에 통째로 쓴다.
    ///
    /// # Errors
    /// 디렉터리를 만들거나 파일을 쓸 수 없으면 I/O 에러를 돌려준다.
    pub fn write_output_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
        ensure_parent(path)?;
        fs::write(path, bytes)
    }
}

pub mod thread {
    //! 스레드 생성. 다른 크레이트는 `std::thread::spawn` 대신 이것을 쓴다
    //! (웹 등 스레드가 없는 플랫폼의 처리를 한곳에 모으기 위해).

    use std::io;

    /// 이름 붙은 백그라운드 스레드를 띄운다 (디버거·프로파일러에 이름이 보인다).
    ///
    /// # Errors
    /// OS가 스레드를 만들지 못하면 I/O 에러.
    pub fn spawn_named<F>(name: &str, body: F) -> io::Result<()>
    where
        F: FnOnce() + Send + 'static,
    {
        std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(body)
            .map(drop)
    }
}

pub mod clock {
    //! 벽시계 시각. 파일 이름·로그 같은 진단 용도 전용이다.
    //! 게임 시뮬레이션은 반드시 `Time` 리소스를 쓴다 (결정성, 코딩 표준 §9).

    use std::time::{SystemTime, UNIX_EPOCH};

    /// 유닉스 시각(밀리초). 시스템 시계가 1970년 이전이면 0.
    #[must_use]
    pub fn unix_millis() -> u128 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis())
    }
}
