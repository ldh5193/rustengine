//! Play / Stop: 편집 중인 문서로 게임을 새 창에서 실행한다 (UE PIE "New Editor Window").
//!
//! ```text
//! Play  문서 → .engine/editor/play.scene.ron → cargo build -p <게임> (백그라운드)
//!       → target/debug/<게임> --restore play.scene.ron --remote 0 --remote-info .engine/editor/play-remote.json
//! Pause/Step  원격 제어 (time.pause / time.resume / time.step)
//! Stop  프로세스 종료. 문서는 Play 전 그대로 (게임이 바꾼 것은 게임 프로세스에만 있었다)
//! ```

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
    child: Mutex<Option<Child>>,
    pending: Option<Mutex<Receiver<Result<Child, String>>>>,
    remote_info: Option<PathBuf>,
    port: Option<u16>,
}

impl std::fmt::Debug for PlaySession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlaySession")
            .field("state", &self.state)
            .field("paused", &self.paused)
            .field("port", &self.port)
            .finish_non_exhaustive()
    }
}

fn log(world: &mut World, line: impl Into<String>) {
    if let Some(s) = world.resource_mut::<EditorState>() {
        s.log(line);
    }
}

fn exe_path(root: &Path, game: &str) -> PathBuf {
    root.join("target")
        .join("debug")
        .join(format!("{game}{}", std::env::consts::EXE_SUFFIX))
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
    let Some(game) = project.game.clone() else {
        log(world, "Play하려면 --game <패키지>로 에디터를 실행하세요");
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
    let info = dir.join("play-remote.json");
    let _ = engine_platform::fs::remove_file(&info);
    let headless = world
        .resource::<engine_app::AppArgs>()
        .is_some_and(|a| a.headless);
    let (sender, receiver) = channel();
    let root = project.root.clone();
    let assets = project.assets.clone();
    let info_arg = info.clone();
    let spawned = engine_platform::thread::spawn_named("editor-play", move || {
        let launch = Launch {
            root: &root,
            game: &game,
            scene: &scene,
            info: &info_arg,
            assets: &assets,
            headless,
        };
        let _ = sender.send(build_and_launch(&launch));
    });
    if let Err(e) = spawned {
        log(world, format!("Play 스레드 실패: {e}"));
        return;
    }
    if let Some(p) = world.resource_mut::<PlaySession>() {
        p.state = PlayState::Starting;
        p.paused = false;
        p.pending = Some(Mutex::new(receiver));
        p.remote_info = Some(info);
        p.port = None;
    }
    log(world, "Play: 빌드·실행 중…");
}

/// Play로 띄울 게임 실행 정보.
struct Launch<'a> {
    root: &'a Path,
    game: &'a str,
    scene: &'a Path,
    info: &'a Path,
    /// 에디터가 편집하는 에셋 폴더 — 게임도 같은 폴더를 읽어야 편집한 프리팹·씬이 그대로 보인다.
    assets: &'a Path,
    headless: bool,
}

fn build_and_launch(launch: &Launch<'_>) -> Result<Child, String> {
    let Launch {
        root,
        game,
        scene,
        info,
        assets,
        headless,
    } = *launch;
    let status = Command::new("cargo")
        .args(["build", "-q", "-p", game])
        .current_dir(root)
        .stdin(Stdio::null())
        .status()
        .map_err(|e| format!("cargo 실행 실패: {e}"))?;
    if !status.success() {
        return Err(format!("`{game}` 빌드 실패 ({status})"));
    }
    let logs = info.parent().map_or_default(|p| p.join("logs"));
    let mut command = Command::new(exe_path(root, game));
    command
        .arg("--restore")
        .arg(scene)
        .arg("--assets")
        .arg(assets)
        .args(["--remote", "0", "--remote-info"])
        .arg(info)
        .arg("--log-dir")
        .arg(&logs)
        .arg("--journal-dir")
        .arg(&logs)
        .current_dir(root)
        .stdin(Stdio::null());
    if headless {
        command.args(["--headless"]);
    }
    command.spawn().map_err(|e| format!("게임 실행 실패: {e}"))
}

/// 실행 준비·종료를 살핀다 (`Update`).
pub fn poll_play(world: &mut World) {
    let mut lines = Vec::new();
    if let Some(p) = world.resource_mut::<PlaySession>() {
        let received = p.pending.as_ref().map(|r| {
            r.lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .try_recv()
        });
        match received {
            Some(Ok(Ok(child))) => {
                lines.push(format!("Play: 게임 실행 (pid {})", child.id()));
                *p.child
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(child);
                p.state = PlayState::Running;
                p.pending = None;
            }
            Some(Ok(Err(e))) => {
                lines.push(format!("Play 실패: {e}"));
                p.state = PlayState::Stopped;
                p.pending = None;
            }
            Some(Err(TryRecvError::Disconnected)) => {
                p.state = PlayState::Stopped;
                p.pending = None;
            }
            Some(Err(TryRecvError::Empty)) | None => {}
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
        p.port = None;
        p.paused = false;
    }
    if let Some(line) = line {
        log(world, line);
    }
}

fn port(p: &mut PlaySession) -> Option<u16> {
    if p.port.is_none() {
        let info = p.remote_info.as_ref()?;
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
