//! 배포 묶음 만들기: `rengine package`를 뒤에서 돌리고 출력을 에디터 로그에 옮긴다.

use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};

use engine_ecs::World;

use crate::EditorState;
use crate::project::Project;

/// 묶기 스레드가 보내는 것.
enum Event {
    Line(String),
    Done(bool),
}

/// 배포 묶음 작업 상태.
#[derive(Default)]
pub struct Packaging {
    /// 돌고 있는지.
    pub running: bool,
    /// 마지막 작업이 성공했는지 (아직 한 적 없으면 `None`).
    pub last_ok: Option<bool>,
    events: Option<Mutex<Receiver<Event>>>,
}

impl std::fmt::Debug for Packaging {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Packaging")
            .field("running", &self.running)
            .field("last_ok", &self.last_ok)
            .finish_non_exhaustive()
    }
}

fn log(world: &mut World, line: impl Into<String>) {
    if let Some(s) = world.resource_mut::<EditorState>() {
        s.log(line);
    }
}

/// 에디터 옆에 설치된 `rengine` (없으면 PATH에서 찾는다).
fn rengine() -> PathBuf {
    let name = format!("rengine{}", std::env::consts::EXE_SUFFIX);
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join(&name)))
        .filter(|path| path.is_file())
        .unwrap_or_else(|| PathBuf::from(name))
}

/// `rengine package`를 돌리며 출력 줄을 보낸다.
fn run(mut command: Command, sender: &Sender<Event>) -> bool {
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(e) => {
            let _ = sender.send(Event::Line(format!("rengine 실행 실패: {e}")));
            return false;
        }
    };
    let errors = child.stderr.take().map(|stderr| {
        let sender = sender.clone();
        engine_platform::thread::spawn_named("editor-package-log", move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                let _ = sender.send(Event::Line(line));
            }
        })
    });
    if let Some(Err(e)) = errors {
        tracing::warn!(target: "editor", "묶기 출력 스레드 실패: {e}");
    }
    if let Some(stdout) = child.stdout.take() {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            let _ = sender.send(Event::Line(line));
        }
    }
    child.wait().is_ok_and(|status| status.success())
}

/// 배포 묶음을 만들기 시작한다 (`ship` = 출시용: 콘솔 없음 + 에셋 묶음, `debug` = 개발 빌드로 빠르게).
pub fn start(world: &mut World, ship: bool, debug: bool) {
    if world.resource::<Packaging>().is_some_and(|p| p.running) {
        log(world, "이미 배포 묶음을 만드는 중입니다");
        return;
    }
    let Some(project) = world.resource::<Project>().cloned() else {
        return;
    };
    let Some(game) = project.game.clone() else {
        log(
            world,
            "묶으려면 게임 프로젝트 폴더에서 실행하거나 --game <패키지>를 주세요",
        );
        return;
    };
    let mut command = Command::new(rengine());
    command
        .args(["package", &game])
        .current_dir(&project.root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if ship {
        command.args(["--ship", "--pak"]);
    }
    if debug {
        command.args(["--debug", "--no-zip"]);
    }
    let (sender, receiver) = channel();
    let spawned = engine_platform::thread::spawn_named("editor-package", move || {
        let ok = run(command, &sender);
        let _ = sender.send(Event::Done(ok));
    });
    if let Err(e) = spawned {
        log(world, format!("묶기 스레드 실패: {e}"));
        return;
    }
    if let Some(p) = world.resource_mut::<Packaging>() {
        p.running = true;
        p.events = Some(Mutex::new(receiver));
    }
    let kind = if ship { "출시용" } else { "개발용" };
    log(world, format!("배포 묶음({kind}) 만드는 중: `{game}`…"));
}

/// 묶기 출력과 끝을 살핀다 (`Update`).
pub fn poll(world: &mut World) {
    let mut lines = Vec::new();
    let mut done = None;
    if let Some(p) = world.resource_mut::<Packaging>() {
        if let Some(events) = &p.events {
            let events = events
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            loop {
                match events.try_recv() {
                    Ok(Event::Line(line)) => lines.push(format!("[묶기] {line}")),
                    Ok(Event::Done(ok)) => done = Some(ok),
                    Err(TryRecvError::Disconnected) if p.running && done.is_none() => {
                        done = Some(false);
                        break;
                    }
                    Err(_) => break,
                }
                if lines.len() >= 200 {
                    break;
                }
            }
        }
        if let Some(ok) = done {
            p.running = false;
            p.last_ok = Some(ok);
            p.events = None;
        }
    }
    for line in lines {
        log(world, line);
    }
    match done {
        Some(true) => log(world, "배포 묶음 완료"),
        Some(false) => log(world, "배포 묶음 실패 (위 [묶기] 줄 참고)"),
        None => {}
    }
}
