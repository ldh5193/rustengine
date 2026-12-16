//! 엔진 공통 명령줄 인자. 엔진이 모르는 인자는 [`AppArgs::rest`]에 남는다.

use std::path::{Path, PathBuf};

/// 엔진 공통 인자. [`AppArgs::from_env`]로 만든다.
#[expect(
    clippy::struct_excessive_bools,
    reason = "명령줄 플래그마다 필드 하나: 서로 독립이라 상태 조합을 이루지 않는다"
)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppArgs {
    /// 창·GPU 없이 실행.
    pub headless: bool,
    /// 지정한 프레임 수만큼 실행 후 종료.
    pub frames: Option<u64>,
    /// 난수 시드.
    pub seed: u64,
    /// 멈춘 채 시작한다 (`time.step`으로만 진행).
    pub paused: bool,
    /// 로그 필터. `None`이면 기본값.
    pub log_filter: Option<String>,
    /// JSON 로그 디렉터리.
    pub log_dir: PathBuf,
    /// 크래시 리포트 디렉터리.
    pub crash_dir: PathBuf,
    /// 스키마를 내보낼 경로.
    pub export_schema: Option<PathBuf>,
    /// 원격 제어 포트. `Some(0)`이면 자동 선택.
    pub remote: Option<u16>,
    /// 원격 서버 주소를 적을 파일.
    pub remote_info: PathBuf,
    /// 명령 저널 디렉터리.
    pub journal_dir: PathBuf,
    /// 재생할 저널 파일.
    pub replay: Option<PathBuf>,
    /// 에셋 폴더.
    pub assets: PathBuf,
    /// 시작 직후 되살릴 라이브 스냅샷.
    pub restore: Option<PathBuf>,
    /// 헤드리스에서도 오프스크린 텍스처에 그린다.
    pub offscreen: bool,
    /// 창·오프스크린 크기 (픽셀).
    pub size: (u32, u32),
    /// 멀티플레이 서버 UDP 포트 (`--serve`).
    pub serve: Option<u16>,
    /// 멀티플레이 서버 주소 (`--connect`).
    pub connect: Option<String>,
    /// 잡 시스템 스레드 수 (0 = 코어 수, 1 = 순차).
    pub threads: usize,
    /// 파이프라인 렌더 스레드로 시작한다.
    pub render_thread: bool,
    /// 전체 화면(테두리 없는 창)으로 시작한다.
    pub fullscreen: bool,
    /// 쓸 GPU: 백엔드(`dx12`·`vulkan`·`metal`·`gl`), `software`, 또는 어댑터 이름의 일부.
    pub gpu: Option<String>,
    /// 실행 환경 보고서를 출력하고 끝낸다.
    pub diagnose: bool,
    /// 로그·크래시·저장 파일을 두는 폴더 (`saved`의 부모). 없으면 작업 폴더, 배포 묶음이면 사용자 데이터 폴더.
    pub data_dir: Option<PathBuf>,
    /// 엔진이 해석하지 않은 나머지 인자.
    pub rest: Vec<String>,
}

impl Default for AppArgs {
    fn default() -> Self {
        Self {
            headless: false,
            frames: None,
            seed: 0,
            paused: false,
            log_filter: None,
            log_dir: PathBuf::from("saved/logs"),
            crash_dir: PathBuf::from("saved/crashes"),
            export_schema: None,
            remote: None,
            serve: None,
            connect: None,
            remote_info: PathBuf::from(".engine/remote.json"),
            journal_dir: PathBuf::from("saved/journal"),
            replay: None,
            assets: PathBuf::from("assets"),
            restore: None,
            offscreen: false,
            size: (1280, 720),
            threads: 0,
            render_thread: false,
            fullscreen: false,
            gpu: None,
            diagnose: false,
            data_dir: None,
            rest: Vec::new(),
        }
    }
}

/// 인자 해석 에러.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ArgsError {
    /// 값이 필요한 플래그 뒤에 값이 없음.
    #[error("`{0}` 뒤에 값이 필요합니다")]
    MissingValue(String),
    /// 숫자여야 하는 값이 숫자가 아님.
    #[error("`{flag}`의 값 `{value}`는 0 이상의 정수여야 합니다")]
    InvalidNumber {
        /// 플래그 이름.
        flag: String,
        /// 받은 값.
        value: String,
    },
    /// 에셋 묶음 파일을 읽지 못함.
    #[error("에셋 묶음 {path}을 읽지 못했습니다: {error}")]
    Pack {
        /// 묶음 경로.
        path: String,
        /// 원인.
        error: String,
    },
}

impl AppArgs {
    /// 프로세스 명령줄에서 읽는다.
    ///
    /// # Errors
    /// 값이 빠졌거나 숫자가 아니거나 에셋 묶음이 깨졌으면 [`ArgsError`].
    pub fn from_env() -> Result<Self, ArgsError> {
        let mut args = Self::parse(std::env::args().skip(1))?;
        if args.gpu.is_none() {
            args.gpu = std::env::var("RENGINE_GPU").ok().filter(|v| !v.is_empty());
        }
        if args.data_dir.is_none() {
            args.data_dir = std::env::var_os("RENGINE_DATA_DIR")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from);
        }
        args.place_saved(packaged_data_dir());
        // 탐색기에서 실행하면 작업 폴더가 실행 파일 폴더가 아닐 수 있다 (배포 묶음).
        if args.assets == Path::new("assets")
            && !engine_platform::fs::is_dir(&args.assets)
            && let Some(beside) = engine_platform::fs::exe_dir().map(|d| d.join("assets"))
            && engine_platform::fs::is_dir(&beside)
        {
            args.assets = beside;
        }
        if !engine_platform::fs::is_dir(&args.assets) {
            let mut candidates = vec![args.assets.with_extension("pak")];
            if let Some(dir) = engine_platform::fs::exe_dir() {
                candidates.push(dir.join("assets.pak"));
            }
            if let Some(pack) = candidates.into_iter().find(|p| p.is_file()) {
                engine_platform::pack::mount(&pack, &args.assets).map_err(|e| ArgsError::Pack {
                    path: pack.display().to_string(),
                    error: e.to_string(),
                })?;
            }
        }
        Ok(args)
    }

    /// 기본값인 저장 폴더들을 데이터 폴더(`--data-dir`, 없으면 `fallback`) 아래로 옮긴다.
    fn place_saved(&mut self, fallback: Option<PathBuf>) {
        if self.data_dir.is_none() {
            self.data_dir = fallback;
        }
        let Some(base) = self.data_dir.clone() else {
            return;
        };
        let defaults = Self::default();
        for (dir, default) in [
            (&mut self.log_dir, defaults.log_dir),
            (&mut self.crash_dir, defaults.crash_dir),
            (&mut self.journal_dir, defaults.journal_dir),
        ] {
            if *dir == default {
                *dir = base.join(default);
            }
        }
    }

    /// 주어진 인자 목록을 해석한다 (프로그램 이름 제외).
    ///
    /// # Errors
    /// 값이 빠졌거나 숫자가 아니면 [`ArgsError`].
    pub fn parse<I, S>(args: I) -> Result<Self, ArgsError>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut out = Self::default();
        let mut iter = args.into_iter().map(Into::into);
        while let Some(arg) = iter.next() {
            let mut value = |flag: &str| iter.next().ok_or(ArgsError::MissingValue(flag.into()));
            match arg.as_str() {
                "--headless" => out.headless = true,
                "--paused" => out.paused = true,
                "--frames" => out.frames = Some(parse_u64("--frames", value("--frames")?)?),
                "--seed" => out.seed = parse_u64("--seed", value("--seed")?)?,
                "--log" => out.log_filter = Some(value("--log")?),
                "--log-dir" => out.log_dir = PathBuf::from(value("--log-dir")?),
                "--crash-dir" => out.crash_dir = PathBuf::from(value("--crash-dir")?),
                "--export-schema" => {
                    out.export_schema = Some(PathBuf::from(value("--export-schema")?));
                }
                "--remote" => {
                    let port = parse_u64("--remote", value("--remote")?)?;
                    out.remote =
                        Some(u16::try_from(port).map_err(|_| ArgsError::InvalidNumber {
                            flag: "--remote".into(),
                            value: port.to_string(),
                        })?);
                }
                "--serve" => {
                    let port = parse_u64("--serve", value("--serve")?)?;
                    out.serve =
                        Some(u16::try_from(port).map_err(|_| ArgsError::InvalidNumber {
                            flag: "--serve".into(),
                            value: port.to_string(),
                        })?);
                }
                "--connect" => out.connect = Some(value("--connect")?.clone()),
                "--remote-info" => out.remote_info = PathBuf::from(value("--remote-info")?),
                "--journal-dir" => out.journal_dir = PathBuf::from(value("--journal-dir")?),
                "--replay" => out.replay = Some(PathBuf::from(value("--replay")?)),
                "--offscreen" => out.offscreen = true,
                "--render-thread" => out.render_thread = true,
                "--fullscreen" => out.fullscreen = true,
                "--gpu" => out.gpu = Some(value("--gpu")?),
                "--diagnose" => out.diagnose = true,
                "--data-dir" => out.data_dir = Some(PathBuf::from(value("--data-dir")?)),
                "--assets" => out.assets = PathBuf::from(value("--assets")?),
                "--restore" => out.restore = Some(PathBuf::from(value("--restore")?)),
                "--size" => out.size = parse_size(value("--size")?)?,
                "--threads" => {
                    let threads = parse_u64("--threads", value("--threads")?)?;
                    out.threads = usize::try_from(threads).unwrap_or(usize::MAX);
                }
                _ => out.rest.push(arg),
            }
        }
        Ok(out)
    }
}

/// 배포 묶음(실행 파일 옆에 에셋)으로 실행 중이면 사용자 데이터 폴더.
///
/// 설치 폴더는 쓰기 금지일 수 있고 작업 폴더는 실행 방법마다 달라서, 묶음은 늘 같은 사용자 폴더에 쓴다.
fn packaged_data_dir() -> Option<PathBuf> {
    let exe_dir = engine_platform::fs::exe_dir()?;
    let packaged = exe_dir.join("assets").is_dir() || exe_dir.join("assets.pak").is_file();
    if !packaged {
        return None;
    }
    let dir = engine_platform::host::user_data_dir(&engine_platform::host::exe_name()?)?;
    engine_platform::host::writable_dir(&dir).then_some(dir)
}

fn parse_size(value: String) -> Result<(u32, u32), ArgsError> {
    let parsed = value
        .split_once(['x', 'X'])
        .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
        .filter(|&(w, h): &(u32, u32)| w > 0 && h > 0);
    parsed.ok_or(ArgsError::InvalidNumber {
        flag: "--size".into(),
        value,
    })
}

fn parse_u64(flag: &str, value: String) -> Result<u64, ArgsError> {
    value.parse().map_err(|_| ArgsError::InvalidNumber {
        flag: flag.into(),
        value,
    })
}

#[cfg(test)]
mod tests {
    use super::{AppArgs, ArgsError};

    #[test]
    fn parses_engine_flags_and_keeps_rest() {
        let args = AppArgs::parse([
            "--headless",
            "--frames",
            "120",
            "--seed",
            "42",
            "--crash-at-frame",
            "30",
        ])
        .unwrap();
        assert!(args.headless);
        assert_eq!(args.frames, Some(120));
        assert_eq!(args.seed, 42);
        assert_eq!(args.rest, vec!["--crash-at-frame", "30"]);
    }

    #[test]
    fn data_dir_moves_only_default_saved_folders() {
        let mut args = AppArgs::parse(["--crash-dir", "elsewhere"]).unwrap();
        args.place_saved(Some("user/game".into()));
        assert_eq!(args.log_dir, std::path::Path::new("user/game/saved/logs"));
        assert_eq!(args.crash_dir, std::path::Path::new("elsewhere"));
        let mut explicit = AppArgs::parse(["--data-dir", "mine"]).unwrap();
        explicit.place_saved(Some("user/game".into()));
        assert_eq!(
            explicit.journal_dir,
            std::path::Path::new("mine/saved/journal")
        );
    }

    #[test]
    fn parses_multiplayer_roles() {
        let server = AppArgs::parse(["--serve", "5000"]).unwrap();
        assert_eq!((server.serve, server.connect), (Some(5000), None));
        let client = AppArgs::parse(["--connect", "127.0.0.1:5000"]).unwrap();
        assert_eq!(client.connect.as_deref(), Some("127.0.0.1:5000"));
        assert!(matches!(
            AppArgs::parse(["--serve", "70000"]),
            Err(ArgsError::InvalidNumber { .. })
        ));
    }

    #[test]
    fn reports_bad_values() {
        assert_eq!(
            AppArgs::parse(["--frames"]),
            Err(ArgsError::MissingValue("--frames".into()))
        );
        assert!(matches!(
            AppArgs::parse(["--frames", "abc"]),
            Err(ArgsError::InvalidNumber { .. })
        ));
    }
}
