//! Play / Stop / 코드 반영: 편집 중인 문서로 게임을 `--restore`로 새 창에서 실행하고, 도는 동안 다시 빌드해 월드를 유지한 채 재시작한다.

use std::io::{BufRead, BufReader, Write as _};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Duration;

use engine_ecs::World;
use serde_json::{Value as Json, json};

use crate::EditorState;
use crate::doc::EditorDoc;
use crate::project::Project;

/// Play 상태.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum PlayState {
    /// 실행 안 함.
    #[default]
    Stopped,
    /// 빌드·실행 준비 중.
    Starting,
    /// 실행 중.
    Running,
}

/// 실행 중인 게임.
#[derive(Default)]
pub struct PlaySession {
    /// 상태.
    pub state: PlayState,
    /// 일시정지 중인지 (마지막으로 보낸 명령 기준).
    pub paused: bool,
    /// 실행 중인 게임을 둔 채 다시 빌드하는 중 (끝나면 월드를 유지한 채 재시작).
    pub reloading: bool,
    child: Mutex<Option<Child>>,
    pending: Option<Mutex<Receiver<Result<PathBuf, String>>>>,
    output: Option<Mutex<Receiver<String>>>,
    launch: Option<Launch>,
    generation: u32,
    port: Option<u16>,
}

impl std::fmt::Debug for PlaySession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlaySession")
            .field("state", &self.state)
            .field("paused", &self.paused)
            .field("reloading", &self.reloading)
            .field("port", &self.port)
            .finish_non_exhaustive()
    }
}

fn log(world: &mut World, line: impl Into<String>) {
    if let Some(s) = world.resource_mut::<EditorState>() {
        s.log(line);
    }
}

/// Play로 띄울 게임 실행 정보.
#[derive(Debug, Clone)]
struct Launch {
    root: PathBuf,
    game: String,
    /// cargo가 만든 실행 파일.
    exe: PathBuf,
    /// 실행할 사본을 두는 폴더 (도는 동안에도 다시 빌드할 수 있게).
    copies: PathBuf,
    scene: PathBuf,
    info: PathBuf,
    /// 다시 빌드할 때 월드를 옮겨 담는 스냅샷.
    snapshot: PathBuf,
    /// 에디터의 에셋 폴더 (게임도 같은 폴더를 읽는다).
    assets: PathBuf,
    headless: bool,
}

/// Play를 시작한다.
pub fn start(world: &mut World) {
    if world
        .resource::<PlaySession>()
        .is_some_and(|p| p.state != PlayState::Stopped)
    {
        log(world, "이미 실행 중입니다 (Stop 먼저)");
        return;
    }
    let Some(project) = world.resource::<Project>().cloned() else {
        return;
    };
    let (Some(game), Some(exe)) = (project.game.clone(), project.game_exe()) else {
        log(
            world,
            "Play하려면 게임 프로젝트 폴더에서 실행하거나 --game <패키지>를 주세요",
        );
        return;
    };
    let Some(text) = world.resource::<EditorDoc>().map(|d| d.scene.to_ron()) else {
        return;
    };
    let dir = project.editor_dir();
    let scene = dir.join("play.scene.ron");
    if let Err(e) = engine_platform::fs::write_output_file(&scene, text.as_bytes()) {
        log(world, format!("Play 씬 쓰기 실패: {e}"));
        return;
    }
    let launch = Launch {
        root: project.root.clone(),
        game,
        exe,
        copies: dir.join("play"),
        scene,
        info: dir.join("play-remote.json"),
        snapshot: dir.join("play-snapshot.scene.ron"),
        assets: project.assets.clone(),
        headless: world
            .resource::<engine_app::AppArgs>()
            .is_some_and(|a| a.headless),
    };
    if begin_build(world, launch, false) {
        log(world, "Play: 빌드·실행 중…");
    }
}

/// 실행 중인 게임을 둔 채 다시 빌드하고, 끝나면 월드를 유지한 채 새 코드로 재시작한다.
pub fn reload(world: &mut World) {
    let launch = world
        .resource::<PlaySession>()
        .filter(|p| p.state == PlayState::Running && !p.reloading)
        .and_then(|p| p.launch.clone());
    let Some(launch) = launch else {
        log(world, "코드 반영: 실행 중인 게임이 없습니다 (Play 먼저)");
        return;
    };
    if begin_build(world, launch, true) {
        log(world, "코드 반영: 빌드 중… (게임은 계속 실행)");
    }
}

/// 빌드 스레드를 띄운다. 실패하면 로그를 남기고 `false`.
fn begin_build(world: &mut World, launch: Launch, reload: bool) -> bool {
    let generation = world
        .resource::<PlaySession>()
        .map_or(0, |p| p.generation + 1);
    let (sender, receiver) = channel();
    let job = launch.clone();
    let spawned = engine_platform::thread::spawn_named("editor-play", move || {
        let _ = sender.send(build(&job, generation));
    });
    if let Err(e) = spawned {
        log(world, format!("Play 스레드 실패: {e}"));
        return false;
    }
    if let Some(p) = world.resource_mut::<PlaySession>() {
        if !reload {
            p.state = PlayState::Starting;
            p.paused = false;
            p.port = None;
        }
        p.reloading = reload;
        p.pending = Some(Mutex::new(receiver));
        p.launch = Some(launch);
        p.generation = generation;
    }
    true
}

/// 게임을 빌드하고 실행할 사본을 만든다. 실패하면 컴파일 오류 줄들.
fn build(launch: &Launch, generation: u32) -> Result<PathBuf, String> {
    let output = Command::new("cargo")
        .args(["build", "-q", "--message-format", "short", "-p"])
        .arg(&launch.game)
        .current_dir(&launch.root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .output()
        .map_err(|e| format!("cargo 실행 실패: {e}"))?;
    if !output.status.success() {
        let text = String::from_utf8_lossy(&output.stderr);
        let lines: Vec<&str> = text
            .lines()
            .filter(|l| l.contains("error"))
            .take(30)
            .collect();
        return Err(format!(
            "`{}` 빌드 실패 ({})\n{}",
            launch.game,
            output.status,
            lines.join("\n")
        ));
    }
    let name = |n: u32| {
        launch.copies.join(format!(
            "{}-{n}{}",
            launch.game,
            std::env::consts::EXE_SUFFIX
        ))
    };
    let copy = name(generation);
    engine_platform::fs::copy_file(&launch.exe, &copy)
        .map_err(|e| format!("{} 복사: {e}", launch.exe.display()))?;
    if generation > 2 {
        let _ = engine_platform::fs::remove_file(&name(generation - 2));
    }
    Ok(copy)
}

/// 빌드된 게임을 띄우고 표준 오류를 줄 단위로 받는 통로를 돌려준다.
fn spawn_game(
    launch: &Launch,
    exe: &Path,
    restore: &Path,
) -> Result<(Child, Receiver<String>), String> {
    let logs = launch.info.parent().map_or_default(|p| p.join("logs"));
    let _ = engine_platform::fs::remove_file(&launch.info);
    let mut command = Command::new(exe);
    command
        .arg("--restore")
        .arg(restore)
        .arg("--assets")
        .arg(&launch.assets)
        .args(["--remote", "0", "--remote-info"])
        .arg(&launch.info)
        .arg("--log-dir")
        .arg(&logs)
        .arg("--journal-dir")
        .arg(&logs)
        .current_dir(&launch.root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    if launch.headless {
        command.args(["--headless"]);
    }
    let mut child = command
        .spawn()
        .map_err(|e| format!("게임 실행 실패: {e}"))?;
    let (sender, receiver) = channel();
    if let Some(stderr) = child.stderr.take() {
        let reader = engine_platform::thread::spawn_named("editor-play-log", move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        if let Err(e) = reader {
            tracing::warn!(target: "editor", "게임 출력 스레드 실패: {e}");
        }
    }
    Ok((child, receiver))
}

/// 실행 중인 게임의 월드를 스냅샷에 담고 끝낸다. 스냅샷을 만들지 못하면 `false`.
fn snapshot_and_exit(world: &mut World, launch: &Launch) -> bool {
    let path = launch.snapshot.display().to_string();
    let saved = call(world, "live.snapshot", &json!({ "path": path })).is_ok();
    let _ = call(world, "engine.exit", &json!({}));
    if let Some(p) = world.resource_mut::<PlaySession>() {
        let mut guard = p
            .child
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(mut child) = guard.take() {
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while matches!(child.try_wait(), Ok(None)) {
                if std::time::Instant::now() > deadline {
                    let _ = child.kill();
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            let _ = child.wait();
        }
        drop(guard);
        p.port = None;
    }
    saved
}

/// 끝난 빌드를 받아 게임을 띄운다 (다시 빌드한 것이면 월드를 옮겨 담아 재시작).
fn finish_build(world: &mut World, built: Result<PathBuf, String>) {
    let Some((launch, reloading)) = world.resource_mut::<PlaySession>().and_then(|p| {
        p.pending = None;
        let reloading = std::mem::take(&mut p.reloading);
        p.launch.clone().map(|l| (l, reloading))
    }) else {
        return;
    };
    let exe = match built {
        Ok(exe) => exe,
        Err(e) => {
            for line in e.lines() {
                log(world, format!("[빌드] {line}"));
            }
            if !reloading && let Some(p) = world.resource_mut::<PlaySession>() {
                p.state = PlayState::Stopped;
            }
            return;
        }
    };
    let restore = if reloading && snapshot_and_exit(world, &launch) {
        launch.snapshot.clone()
    } else {
        launch.scene.clone()
    };
    let line = match spawn_game(&launch, &exe, &restore) {
        Ok((child, output)) => {
            let line = if reloading {
                format!("코드 반영: 새 코드로 재시작 (pid {})", child.id())
            } else {
                format!("Play: 게임 실행 (pid {})", child.id())
            };
            if let Some(p) = world.resource_mut::<PlaySession>() {
                *p.child
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(child);
                p.output = Some(Mutex::new(output));
                p.state = PlayState::Running;
                p.paused = false;
            }
            line
        }
        Err(e) => {
            if let Some(p) = world.resource_mut::<PlaySession>() {
                p.state = PlayState::Stopped;
            }
            format!("Play 실패: {e}")
        }
    };
    log(world, line);
}

/// 실행 준비·게임 출력·종료를 살핀다 (`Update`).
pub fn poll_play(world: &mut World) {
    let mut lines = Vec::new();
    let mut built = None;
    if let Some(p) = world.resource_mut::<PlaySession>() {
        let received = p.pending.as_ref().map(|r| {
            r.lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .try_recv()
        });
        match received {
            Some(Ok(result)) => built = Some(result),
            Some(Err(TryRecvError::Disconnected)) => {
                built = Some(Err("빌드 스레드가 끝났습니다".to_owned()));
            }
            Some(Err(TryRecvError::Empty)) | None => {}
        }
        if let Some(output) = &p.output {
            let stderr = output
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            lines.extend(stderr.try_iter().take(200).map(|l| format!("[게임] {l}")));
        }
        if p.state == PlayState::Running {
            let mut guard = p
                .child
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(child) = guard.as_mut()
                && let Ok(Some(status)) = child.try_wait()
            {
                lines.push(format!("게임 종료 ({status})"));
                *guard = None;
                drop(guard);
                p.state = PlayState::Stopped;
                p.port = None;
            }
        }
    }
    for line in lines {
        log(world, line);
    }
    if let Some(built) = built {
        finish_build(world, built);
    }
}

/// Stop: 게임을 끝낸다.
pub fn stop(world: &mut World) {
    let mut line = None;
    if let Some(p) = world.resource_mut::<PlaySession>() {
        let mut guard = p
            .child
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(mut child) = guard.take() {
            let _ = child.kill();
            let _ = child.wait();
            line = Some("Stop: 게임 종료".to_owned());
        }
        drop(guard);
        p.state = PlayState::Stopped;
        p.pending = None;
        p.reloading = false;
        p.port = None;
        p.paused = false;
    }
    if let Some(line) = line {
        log(world, line);
    }
}

fn port(p: &mut PlaySession) -> Option<u16> {
    if p.port.is_none() {
        let info = &p.launch.as_ref()?.info;
        let text = engine_platform::fs::read_text(info).ok()?;
        let json: Json = serde_json::from_str(&text).ok()?;
        p.port = json["port"].as_u64().and_then(|v| u16::try_from(v).ok());
    }
    p.port
}

/// 실행 중인 게임에 원격 명령을 보내고 결과를 받는다.
///
/// # Errors
/// 실행 중이 아니거나 연결·응답이 실패하면.
pub fn call(world: &mut World, method: &str, params: &Json) -> Result<Json, String> {
    let port = world
        .resource_mut::<PlaySession>()
        .filter(|p| p.state == PlayState::Running)
        .and_then(port)
        .ok_or_else(|| "실행 중인 게임이 없습니다 (또는 아직 원격 주소가 없음)".to_owned())?;
    let mut stream = TcpStream::connect(("127.0.0.1", port)).map_err(|e| e.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .map_err(|e| e.to_string())?;
    let request = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
    writeln!(stream, "{request}").map_err(|e| e.to_string())?;
    let mut line = String::new();
    BufReader::new(stream)
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    let reply: Json = serde_json::from_str(&line).map_err(|e| e.to_string())?;
    if let Some(error) = reply.get("error") {
        return Err(error.to_string());
    }
    Ok(reply["result"].clone())
}

/// 일시정지 ↔ 재개.
pub fn toggle_pause(world: &mut World) {
    let paused = world.resource::<PlaySession>().is_some_and(|p| p.paused);
    let method = if paused { "time.resume" } else { "time.pause" };
    match call(world, method, &json!({})) {
        Ok(_) => {
            if let Some(p) = world.resource_mut::<PlaySession>() {
                p.paused = !paused;
            }
        }
        Err(e) => log(world, format!("{method} 실패: {e}")),
    }
}

/// 한 프레임 진행 (멈춘 상태로).
pub fn step(world: &mut World) {
    if world.resource::<PlaySession>().is_some_and(|p| !p.paused) {
        toggle_pause(world);
    }
    if let Err(e) = call(world, "time.step", &json!({ "frames": 1 })) {
        log(world, format!("time.step 실패: {e}"));
    }
}

impl Drop for PlaySession {
    fn drop(&mut self) {
        if let Some(mut child) = self
            .child
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
