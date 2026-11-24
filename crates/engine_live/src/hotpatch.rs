//! 1단 핫패치: dx 개발 서버(`dx serve --hot-patch`)의 패치를 받아 **프레임 경계**에서 적용한다.
//!
//! ```text
//! dx (파일 저장 감지 → 패치 빌드 ~0.5초) ──웹소켓──▶ 수신 스레드: 큐에 넣기만 함
//!                                                      │
//! 다음 프레임 Stage::Commands ◀────────────────────────┘ apply → 컴포넌트 모양 재확인 (dirty-schema)
//! dx 전체 재빌드 시작 (FullReloadStart) → 월드 스냅샷 저장 + 일시정지 → dx가 새 프로세스 실행 → 자동 복원
//! ```

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Mutex, PoisonError};
use std::time::Instant;

use dioxus_devtools::DevserverMsg;
use engine_app::{App, Stage};
use engine_ecs::World;
use engine_reflect::TypeInfo;
use engine_scene::{SaveBlock, TypeRegistry};
use engine_time::Time;

use crate::{LiveState, PendingRestore, SchemaFields, fields_of, schema_changes, write_snapshot};

/// dx 전체 재빌드 때 쓰는 스냅샷 (새 프로세스가 시작하면 읽고 지운다).
const DX_SNAPSHOT: &str = ".engine/live/dx-restart.scene.ron";
/// 이보다 오래된 재시작 스냅샷은 무시한다 (dx를 끄고 나중에 다시 켠 경우).
const FRESH_MS: u64 = 10 * 60 * 1000;

enum Msg {
    Patch(subsecond::JumpTable, u64),
    Restarting,
    RestartFailed,
}

struct Inbox(Mutex<Receiver<Msg>>);

/// 우리가 재빌드 때문에 멈췄는지 (실패하면 다시 푼다).
struct PausedForRestart(bool);

pub(crate) fn install(app: &mut App) {
    if std::env::var_os("DIOXUS_CLI_ENABLED").is_none() {
        tracing::info!(target: "live", "hotpatch 빌드지만 dx 밖에서 실행 중 — 핫패치를 받지 않습니다");
        return;
    }
    let (tx, rx) = mpsc::channel();
    let pid = std::process::id();
    dioxus_devtools::connect(move |msg| {
        let msg = match msg {
            DevserverMsg::HotReload(hot) if hot.for_pid == Some(pid) => match hot.jump_table {
                Some(table) => Msg::Patch(table, hot.ms_elapsed),
                None => return,
            },
            DevserverMsg::FullReloadStart => Msg::Restarting,
            DevserverMsg::FullReloadFailed => Msg::RestartFailed,
            _ => return,
        };
        let _ = tx.send(msg);
    });
    app.insert_resource(Inbox(Mutex::new(rx)))
        .add_systems(Stage::Commands, receive);
    if let Some(state) = app.world_mut().resource_mut::<LiveState>() {
        state.connected = true;
    }
    let snapshot = PathBuf::from(DX_SNAPSHOT);
    if !app.world().contains_resource::<PendingRestore>() && fresh(&snapshot) {
        tracing::info!(target: "live", "dx 재시작 스냅샷을 찾았습니다 — 첫 프레임에 복원");
        app.insert_resource(PendingRestore(snapshot, true));
    }
    tracing::info!(target: "live", "dx 개발 서버 연결 — 함수 본문을 고쳐 저장하면 실행 중에 반영됩니다");
}

fn fresh(path: &Path) -> bool {
    let mut meta = path.as_os_str().to_owned();
    meta.push(".meta.json");
    let written = engine_platform::fs::read_text(Path::new(&meta))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|m| m["unix_ms"].as_u64());
    written.is_some_and(|ms| {
        engine_platform::clock::unix_millis().saturating_sub(u128::from(ms)) < u128::from(FRESH_MS)
    })
}

fn receive(world: &mut World) {
    let messages: Vec<Msg> = match world.resource::<Inbox>() {
        Some(inbox) => inbox
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .try_iter()
            .collect(),
        None => return,
    };
    for msg in messages {
        match msg {
            Msg::Patch(table, build_ms) => apply(world, table, build_ms),
            Msg::Restarting => {
                if let Err(error) = write_snapshot(world, Path::new(DX_SNAPSHOT)) {
                    tracing::error!(target: "live", %error, "재시작 스냅샷 실패 — 재시작하면 월드가 처음 상태가 됩니다");
                }
                let paused = world.resource::<Time>().is_some_and(Time::is_paused);
                if let Some(time) = world.resource_mut::<Time>() {
                    time.set_paused(true);
                }
                world.insert_resource(PausedForRestart(!paused));
                tracing::info!(target: "live", "dx 전체 재빌드 중 — 월드를 저장하고 멈춥니다 (새 실행 파일에서 이어서 시작)");
            }
            Msg::RestartFailed => {
                let _ = engine_platform::fs::remove_file(Path::new(DX_SNAPSHOT));
                if let Some(PausedForRestart(true)) = world.remove_resource::<PausedForRestart>()
                    && let Some(time) = world.resource_mut::<Time>()
                {
                    time.set_paused(false);
                }
                tracing::warn!(target: "live", "dx 재빌드 실패 — 이전 코드로 계속 실행합니다");
            }
        }
    }
}

fn apply(world: &mut World, table: subsecond::JumpTable, build_ms: u64) {
    let frame = world.resource::<Time>().map_or(0, Time::frame);
    let started = Instant::now();
    if let Err(error) = engine_platform::hotpatch::apply(table) {
        tracing::error!(target: "live", frame, %error, "핫패치 적용 실패");
        return;
    }
    let apply_us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
    let patches = world.resource_mut::<LiveState>().map_or(0, |s| {
        s.patches += 1;
        s.patches
    });
    tracing::info!(target: "live", frame, build_ms, apply_us, patches, "핫패치 적용");
    check_schema(world);
}

/// 패치된 코드 기준으로 컴포넌트 모양을 다시 얻어 등록 시점과 비교한다.
fn check_schema(world: &mut World) {
    let Some(registry) = world.resource::<TypeRegistry>() else {
        return;
    };
    let signature = |info: &TypeInfo| -> Vec<String> {
        let mut names = fields_of(info);
        if let engine_reflect::TypeKind::Struct(fields)
        | engine_reflect::TypeKind::TupleStruct(fields) = info.kind
        {
            names = fields
                .iter()
                .map(|f| format!("{}: {}", f.name, f.type_name))
                .collect();
        }
        names
    };
    let mut before = SchemaFields::new();
    let mut after = SchemaFields::new();
    for registration in registry.iter() {
        // 함수 포인터를 HotFn으로 부르면 점프 테이블의 새 버전이 실행된다 (패치된 타입 정보).
        let now = subsecond::HotFn::current(registration.info_fn()).call(());
        before.insert(
            registration.name().to_owned(),
            signature(registration.info()),
        );
        after.insert(registration.name().to_owned(), signature(&now));
    }
    let changes = schema_changes(&before, &after);
    if changes.is_empty() {
        return;
    }
    tracing::warn!(
        target: "live",
        "핫패치가 컴포넌트 모양을 바꿨습니다 ({}) — 월드 데이터는 옛 모양이라 재시작이 필요합니다. \
         dx 창에서 `r`(전체 재빌드)을 누르면 월드를 유지한 채 재시작합니다. 그때까지 씬 저장을 막습니다",
        changes.join("; ")
    );
    world.insert_resource(SaveBlock(format!(
        "핫패치로 컴포넌트 모양이 바뀜 ({}) — 재시작 필요",
        changes.join("; ")
    )));
    if let Some(state) = world.resource_mut::<LiveState>() {
        state.dirty_schema = Some(changes);
    }
}
