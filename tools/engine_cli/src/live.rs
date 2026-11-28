//! `rengine live <패키지>`: 라이브 코딩 2단 감독자 (설계 §4.8).
//!
//! ```text
//! 빌드 → 실행 파일 복사본 실행 (원본은 다음 빌드가 덮어쓸 수 있게: Windows는 실행 중인 exe를 못 덮어씀)
//!   │
//!   └─ 소스 감시 (crates/, examples/, 0.3초 폴링)
//!        저장 감지 → 게임이 도는 동안 빌드
//!          실패 → 컴파일 에러 출력, 게임은 이전 코드로 계속
//!          성공 → live.snapshot → engine.exit → 새 복사본을 --restore로 실행 → live.status로 결과 보고
//! ```
//!
//! 게임이 스스로 끝나면(창 닫기, `engine.exit`) 감독자도 같은 종료 코드로 끝난다.
//! 원격 주소 파일(`.engine/remote.json`)은 재시작할 때마다 갱신되므로 MCP 브리지는 그대로 다시 붙는다.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Stdio};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result, bail};
use serde_json::{Value as Json, json};

const POLL: Duration = Duration::from_millis(300);
const SNAPSHOT: &str = ".engine/live/snapshot.scene.ron";
const WATCH_DIRS: &[&str] = &["crates", "examples"];

/// 명령줄: `rengine live <패키지> [--release] [-- <게임 인자>..]`
pub struct LiveOptions {
    package: String,
    release: bool,
    game_args: Vec<String>,
}

impl LiveOptions {
    /// 인자를 해석한다.
    ///
    /// # Errors
    /// 패키지 이름이 없으면.
    pub fn parse(args: &[String]) -> Result<Self> {
        let mut package = None;
        let mut release = false;
        let mut game_args = Vec::new();
        let mut iter = args.iter();
        while let Some(arg) = iter.next() {
            match arg.as_str() {
                "--release" => release = true,
                "--" => {
                    game_args.extend(iter.by_ref().cloned());
                }
                other if package.is_none() && !other.starts_with('-') => {
                    package = Some(other.to_owned());
                }
                other => bail!("알 수 없는 인자: {other}"),
            }
        }
        Ok(Self {
            package: package.context("패키지 이름이 필요합니다 (예: rengine live dodge)")?,
            release,
            game_args,
        })
    }
}

/// 한 줄 JSON-RPC 클라이언트 (엔진 원격 제어).
struct Rpc {
    reader: BufReader<TcpStream>,
    writer: TcpStream,
    id: u64,
}

impl Rpc {
    fn connect(info: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(info)?;
        let info: Json = serde_json::from_str(&text)?;
        let port = info["port"]
            .as_u64()
            .and_then(|p| u16::try_from(p).ok())
            .context("주소 파일에 port가 없습니다")?;
        let writer = TcpStream::connect_timeout(
            &(Ipv4Addr::LOCALHOST, port).into(),
            Duration::from_secs(5),
        )?;
        writer.set_read_timeout(Some(Duration::from_secs(30)))?;
        Ok(Self {
            reader: BufReader::new(writer.try_clone()?),
            writer,
            id: 0,
        })
    }

    fn call(&mut self, method: &str, params: &Json) -> Result<Json> {
        self.id += 1;
        let request =
            json!({ "jsonrpc": "2.0", "id": self.id, "method": method, "params": params });
        writeln!(self.writer, "{request}")?;
        self.writer.flush()?;
        loop {
            let mut line = String::new();
            if self.reader.read_line(&mut line)? == 0 {
                bail!("엔진이 연결을 끊었습니다");
            }
            let response: Json = serde_json::from_str(&line)?;
            if response["id"].as_u64() != Some(self.id) {
                continue;
            }
            if let Some(error) = response.get("error") {
                bail!("{method} 실패: {error}");
            }
            return Ok(response.get("result").cloned().unwrap_or(Json::Null));
        }
    }
}

type Stamps = BTreeMap<PathBuf, SystemTime>;

fn scan(dir: &Path, out: &mut Stamps) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if path.file_name().is_some_and(|n| n == "target") {
                continue;
            }
            scan(&path, out);
        } else if path
            .extension()
            .is_some_and(|e| e == "rs" || e == "toml" || e == "wgsl")
            && let Ok(modified) = entry.metadata().and_then(|m| m.modified())
        {
            out.insert(path, modified);
        }
    }
}

fn sources() -> Stamps {
    let mut stamps = Stamps::new();
    for dir in WATCH_DIRS {
        scan(Path::new(dir), &mut stamps);
    }
    stamps
}

fn changed(before: &Stamps, after: &Stamps) -> Vec<PathBuf> {
    after
        .iter()
        .filter(|(path, stamp)| before.get(*path) != Some(stamp))
        .map(|(path, _)| path.clone())
        .chain(before.keys().filter(|p| !after.contains_key(*p)).cloned())
        .collect()
}

/// 감독하는 게임 프로세스. 버려지면(에러로 빠져나가도) 죽이고 기다린다 — 감독자가 끝난 뒤 게임이 남지 않게
/// (xtask의 `KillOnDrop`과 같은 장치).
struct Game(Child);

impl Game {
    /// 끝났으면 종료 상태.
    fn try_wait(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> {
        self.0.try_wait()
    }

    /// 죽이고 끝날 때까지 기다린다 (이미 끝났으면 기다리기만).
    fn kill_and_wait(&mut self) {
        if matches!(self.0.try_wait(), Ok(None)) {
            let _ = self.0.kill();
        }
        let _ = self.0.wait();
    }
}

impl Drop for Game {
    fn drop(&mut self) {
        self.kill_and_wait();
    }
}

struct Supervisor {
    options: LiveOptions,
    info: PathBuf,
    generation: u32,
}

impl Supervisor {
    fn exe(&self) -> PathBuf {
        let profile = if self.options.release {
            "release"
        } else {
            "debug"
        };
        PathBuf::from("target").join(profile).join(format!(
            "{}{}",
            self.options.package,
            std::env::consts::EXE_SUFFIX
        ))
    }

    /// 빌드한다. 실패하면 컴파일러 출력.
    fn build(&self) -> Result<Duration, String> {
        let started = Instant::now();
        let mut command = Command::new("cargo");
        command.args([
            "build",
            "-p",
            &self.options.package,
            "--message-format",
            "short",
        ]);
        if self.options.release {
            command.arg("--release");
        }
        let output = command
            .stdout(Stdio::null())
            .output()
            .map_err(|e| format!("cargo 실행 실패: {e}"))?;
        if output.status.success() {
            Ok(started.elapsed())
        } else {
            let text = String::from_utf8_lossy(&output.stderr);
            let errors: Vec<&str> = text
                .lines()
                .filter(|l| l.contains("error") || l.contains("warning: unused"))
                .take(20)
                .collect();
            Err(errors.join("\n"))
        }
    }

    /// 빌드 결과를 복사해 실행한다.
    fn launch(&mut self, restore: bool) -> Result<Game> {
        self.generation += 1;
        let dir = PathBuf::from("target/live");
        std::fs::create_dir_all(&dir)?;
        let copy = dir.join(format!(
            "{}-{}{}",
            self.options.package,
            self.generation,
            std::env::consts::EXE_SUFFIX
        ));
        std::fs::copy(self.exe(), &copy)
            .with_context(|| format!("{} 복사", self.exe().display()))?;
        // 지난 복사본 정리 (실행 중이면 실패해도 그만)
        if self.generation > 2 {
            let old = dir.join(format!(
                "{}-{}{}",
                self.options.package,
                self.generation - 2,
                std::env::consts::EXE_SUFFIX
            ));
            let _ = std::fs::remove_file(old);
        }
        let _ = std::fs::remove_file(&self.info);
        let mut command = Command::new(&copy);
        command.args(&self.options.game_args);
        if !self.options.game_args.iter().any(|a| a == "--remote") {
            command.args(["--remote", "0"]);
        }
        if !self.options.game_args.iter().any(|a| a == "--remote-info") {
            command.arg("--remote-info").arg(&self.info);
        }
        if restore {
            command.args(["--restore", SNAPSHOT]);
        }
        // 바로 감싼다: 아래에서 실패하면 `Game`이 버려지며 프로세스를 죽인다.
        let mut game = Game(
            command
                .spawn()
                .with_context(|| format!("{} 실행", copy.display()))?,
        );
        self.wait_for_remote(&mut game)?;
        Ok(game)
    }

    fn wait_for_remote(&self, game: &mut Game) -> Result<()> {
        let pid = game.0.id();
        let deadline = Instant::now() + Duration::from_secs(60);
        while Instant::now() < deadline {
            if let Some(status) = game.try_wait()? {
                bail!("게임이 원격 제어 서버를 열기 전에 끝났습니다 ({status})");
            }
            if let Ok(text) = std::fs::read_to_string(&self.info)
                && let Ok(info) = serde_json::from_str::<Json>(&text)
                && info["pid"].as_u64() == Some(u64::from(pid))
            {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        bail!("게임이 원격 제어 서버를 열지 않았습니다 (60초)")
    }

    /// 스냅샷 → 종료 → 새 실행 파일로 복원. (새 프로세스, 중단 시간)
    fn restart(&mut self, child: &mut Game) -> Result<(Game, Duration)> {
        let stop = Instant::now();
        let mut rpc = Rpc::connect(&self.info)?;
        let snap = rpc.call("live.snapshot", &json!({ "path": SNAPSHOT }))?;
        let _ = rpc.call("engine.exit", &json!({}));
        let deadline = Instant::now() + Duration::from_secs(5);
        while child.try_wait()?.is_none() {
            if Instant::now() > deadline {
                child.kill_and_wait();
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let child = self.launch(true)?;
        let downtime = stop.elapsed();
        let status = Rpc::connect(&self.info)?.call("live.status", &json!({}))?;
        let restored = &status["restored"];
        println!(
            "[live] 재시작 완료: 중단 {}ms, 엔티티 {}개 복원 (스냅샷 프레임 {}), 저장 안 된 엔티티 {}개",
            downtime.as_millis(),
            restored["entities"],
            restored["snapshot_frame"],
            snap["unsaved_entities"]
        );
        let changes = restored["changes"].as_array().cloned().unwrap_or_default();
        if changes.is_empty() {
            println!("[live]   컴포넌트 모양 변화 없음");
        }
        for change in changes {
            println!("[live]   {}", change.as_str().unwrap_or_default());
        }
        for warning in restored["warnings"].as_array().into_iter().flatten() {
            println!("[live]   경고: {}", warning.as_str().unwrap_or_default());
        }
        Ok((child, downtime))
    }
}

fn exit_code(status: std::process::ExitStatus) -> ExitCode {
    ExitCode::from(
        status
            .code()
            .and_then(|c| u8::try_from(c).ok())
            .unwrap_or(1),
    )
}

/// 감독 루프. 게임이 스스로 끝나면 그 종료 코드를 돌려준다.
///
/// # Errors
/// 첫 빌드 실패, 실행 실패 등.
pub fn run(options: LiveOptions) -> Result<ExitCode> {
    let info = options
        .game_args
        .iter()
        .position(|a| a == "--remote-info")
        .and_then(|i| options.game_args.get(i + 1))
        .map_or_else(|| PathBuf::from(".engine/remote.json"), PathBuf::from);
    let mut supervisor = Supervisor {
        info,
        options,
        generation: 0,
    };
    println!("[live] {} 빌드 중...", supervisor.options.package);
    let took = supervisor.build().map_err(anyhow::Error::msg)?;
    println!("[live] 빌드 {:.1}초 — 실행", took.as_secs_f32());
    let mut child = supervisor.launch(false)?;
    let mut stamps = sources();
    println!(
        "[live] 소스 감시 중 ({} 파일). 저장하면 게임이 도는 동안 빌드하고, 월드를 유지한 채 재시작합니다",
        stamps.len()
    );
    loop {
        std::thread::sleep(POLL);
        if let Some(status) = child.try_wait()? {
            println!("[live] 게임이 종료됐습니다 ({status}) — 감독을 끝냅니다");
            return Ok(exit_code(status));
        }
        let now = sources();
        let files = changed(&stamps, &now);
        if files.is_empty() {
            continue;
        }
        // 저장이 몰려 올 수 있으니 잠깐 더 기다린다
        std::thread::sleep(POLL);
        stamps = sources();
        println!(
            "[live] 변경 감지: {}",
            files
                .iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        );
        match supervisor.build() {
            Err(errors) => {
                println!("[live] 빌드 실패 — 게임은 이전 코드로 계속 실행합니다:\n{errors}");
            }
            Ok(took) => {
                // 빌드하는 동안 게임이 스스로 끝났으면 다시 띄우지 않고 그 종료 코드로 끝낸다.
                if let Some(status) = child.try_wait()? {
                    println!("[live] 게임이 종료됐습니다 ({status}) — 감독을 끝냅니다");
                    return Ok(exit_code(status));
                }
                println!("[live] 빌드 {:.1}초 — 재시작 (2단)", took.as_secs_f32());
                match supervisor.restart(&mut child) {
                    Ok((next, _)) => child = next,
                    Err(error) => {
                        println!("[live] 재시작 실패: {error:#} — 새 코드로 처음부터 시작합니다");
                        child.kill_and_wait();
                        child = supervisor.launch(false)?;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    use super::Game;

    #[test]
    fn game_is_killed_when_dropped() {
        // 표준 입력을 기다리며 스스로는 끝나지 않는 프로세스
        let child = Command::new("rustc")
            .arg("-")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut game = Game(child);
        assert!(game.try_wait().unwrap().is_none(), "아직 도는 중");
        let started = Instant::now();
        let mut stdin = game.0.stdin.take();
        drop(game); // 죽이고 기다린다 — 죽이지 않으면 여기서 멈춘다
        assert!(started.elapsed() < Duration::from_secs(10));
        stdin.take();
    }
}
