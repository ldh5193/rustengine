//! 명령 레지스트리: 사람(콘솔·인스펙터)과 AI(MCP)가 **같은 함수**로 엔진을 조작한다 (설계 §5).
//!
//! UE 대응: 콘솔 명령(`IConsoleManager`, `Exec`)과 Remote Control API를 하나로 합친 것.
//! 차이점: 인자 스키마가 리플렉션에서 자동으로 나오고(AI가 `cmd.describe`로 스스로 발견),
//! 명령은 프레임의 정해진 지점(`Stage::Commands`, 시간 갱신 전)에서만 실행되며, 바꾼 명령은 저널에 기록돼 재생된다.
//!
//! ```ignore
//! /// 지정한 엔티티의 체력을 최대로 채운다.
//! #[derive(Reflect, Default)]
//! struct Heal {
//!     /// 엔티티 이름 또는 ID (`3v0`)
//!     entity: String,
//! }
//!
//! impl Command for Heal {
//!     const NAME: &'static str = "game.heal";
//!     const ACCESS: Access = Access::Write;
//!     fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
//!         let entity = ctx.resolve_entity(&self.entity)?;
//!         // ...
//!         Ok(json!({ "healed": entity.to_string() }))
//!     }
//! }
//!
//! app.register_command::<Heal>();
//! ```
//!
//! ```text
//! 원격 서버·콘솔·저널 재생 ──► CommandQueue ──► (Stage::Commands) process_commands ──► CommandRegistry
//!                                                    │  time.step 뒤에는 단계가 끝날 때까지 다음 명령 대기
//!                                                    └► 바꾼 명령은 Journal(JSONL)에 프레임 번호와 기록
//! ```

pub mod builtin;
pub mod diag;
mod entity_ref;
mod error;
mod journal;
mod queue;

use std::collections::BTreeMap;

use engine_app::{App, AppArgs, FrameClock, Plugin, Stage};
use engine_ecs::{Entity, World};
use engine_reflect::{Reflect, TypeInfo};
use engine_time::Time;
pub use serde_json::{Value as Json, json};

/// JSON 객체.
pub type JsonMap = serde_json::Map<String, Json>;

pub use entity_ref::{describe_entity, resolve_entity};
pub use error::{CommandError, codes};
pub use journal::{Journal, JournalEntry, Replay};
pub use queue::{
    CommandBarrier, CommandQueue, CommandRequest, CommandResponse, CommandSender, Reply, Source,
};

/// 명령의 위험 등급. MCP 클라이언트는 `Destructive` 명령 전에 사람에게 확인을 받을 수 있다 (설계 §5.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// 조회만 한다. 저널에 기록하지 않는다.
    Read,
    /// 상태를 바꾼다 (되돌릴 수 있는 수준).
    Write,
    /// 지우거나 끝낸다 (엔티티 삭제, 종료).
    Destructive,
}

impl Access {
    /// `read` / `write` / `destructive`.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::Destructive => "destructive",
        }
    }
}

/// 명령 실행 중에 쓸 수 있는 것들.
pub struct CommandContext<'a> {
    /// 게임 월드.
    pub world: &'a mut World,
    /// 명령 목록 (`cmd.list`가 쓴다).
    pub registry: &'a CommandRegistry,
    /// 누가 보냈는지.
    pub source: Source,
}

impl CommandContext<'_> {
    /// 이름(`Name`), 씬 키(`hero/pet`), ID(`3v0`) 중 하나로 엔티티를 찾는다.
    ///
    /// # Errors
    /// 없거나 같은 이름이 여럿이면 `ENTITY_NOT_FOUND` / `AMBIGUOUS_ENTITY`.
    pub fn resolve_entity(&mut self, text: &str) -> Result<Entity, CommandError> {
        resolve_entity(self.world, text)
    }

    /// 현재 프레임 번호.
    #[must_use]
    pub fn frame(&self) -> u64 {
        self.world
            .resource::<engine_time::Time>()
            .map_or(0, engine_time::Time::frame)
    }
}

/// 명령 하나. 인자 구조체에 `#[derive(Reflect)]`를 붙이고 이 트레이트를 구현한다.
///
/// - 구조체의 `///` 문서 주석 → 명령 설명 (첫 줄이 `cmd.list`의 요약)
/// - 필드의 `///` 문서 주석 → 인자 설명
/// - `Option<T>` 필드 → 선택 인자
pub trait Command: Reflect + Sized + 'static {
    /// `분류.동사` 형식 이름 (`time.step`).
    const NAME: &'static str;
    /// 위험 등급.
    const ACCESS: Access;

    /// 실행한다. 결과는 JSON.
    ///
    /// # Errors
    /// 실패 원인을 안정적인 코드와 해결 힌트로 돌려준다.
    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError>;
}

type RunFn = fn(&mut CommandContext<'_>, &Json) -> Result<Json, CommandError>;

/// 등록된 명령 하나.
pub struct CommandEntry {
    name: &'static str,
    access: Access,
    info: fn() -> TypeInfo,
    run: RunFn,
}

impl CommandEntry {
    /// 이름.
    #[must_use]
    pub fn name(&self) -> &'static str {
        self.name
    }

    /// 위험 등급.
    #[must_use]
    pub fn access(&self) -> Access {
        self.access
    }

    /// 인자 타입 정보.
    #[must_use]
    pub fn info(&self) -> TypeInfo {
        (self.info)()
    }

    /// 설명 전체 (인자 구조체의 문서 주석).
    #[must_use]
    pub fn docs(&self) -> &'static str {
        (self.info)().docs
    }

    /// 한 줄 요약.
    #[must_use]
    pub fn summary(&self) -> &'static str {
        self.docs().lines().next().unwrap_or_default()
    }

    /// 인자의 JSON Schema.
    #[must_use]
    pub fn params_schema(&self) -> Json {
        let mut schema = engine_reflect::json::schema(&self.info());
        // 인자 없는 명령도 MCP 도구 스키마가 "object"여야 한다.
        if let Json::Object(map) = &mut schema {
            map.remove("description");
        }
        schema
    }
}

/// 명령 목록. 리소스로 월드에 들어 있다.
#[derive(Default)]
pub struct CommandRegistry {
    entries: BTreeMap<&'static str, CommandEntry>,
}

impl CommandRegistry {
    /// 기본 명령(`builtin`)이 등록된 레지스트리.
    #[must_use]
    pub fn with_builtins() -> Self {
        let mut registry = Self::default();
        builtin::register_all(&mut registry);
        registry
    }

    /// 명령을 등록한다. 같은 이름이 있으면 경고 후 교체한다.
    pub fn register<C: Command>(&mut self) -> &mut Self {
        let entry = CommandEntry {
            name: C::NAME,
            access: C::ACCESS,
            info: C::type_info,
            run: |ctx, params| {
                let info = C::type_info();
                let value = engine_reflect::json::from_json(params, &info)
                    .map_err(|e| CommandError::invalid_args(C::NAME, &e))?;
                let command =
                    C::from_value(&value).map_err(|e| CommandError::invalid_args(C::NAME, &e))?;
                command.run(ctx)
            },
        };
        if self.entries.insert(C::NAME, entry).is_some() {
            tracing::warn!(command = C::NAME, "같은 이름의 명령을 교체했습니다");
        }
        self
    }

    /// 이름으로 찾는다.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&CommandEntry> {
        self.entries.get(name)
    }

    /// 이름순으로 순회한다.
    pub fn iter(&self) -> impl Iterator<Item = &CommandEntry> {
        self.entries.values()
    }

    /// 명령 수.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// 비어 있는지.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// 명령을 바로 실행한다 (큐를 거치지 않음 — 테스트, 콘솔, 큐 처리기가 쓴다).
    ///
    /// # Errors
    /// 없는 명령이면 `UNKNOWN_COMMAND`, 인자가 틀리면 `INVALID_ARGS`, 그 밖에는 명령이 돌려준 에러.
    pub fn execute(
        &self,
        world: &mut World,
        source: Source,
        method: &str,
        params: &Json,
    ) -> Result<Json, CommandError> {
        let Some(entry) = self.entries.get(method) else {
            return Err(CommandError::unknown_command(method, self));
        };
        let mut ctx = CommandContext {
            world,
            registry: self,
            source,
        };
        (entry.run)(&mut ctx, params)
    }
}

/// App에 명령 등록 함수를 더한다.
pub trait CommandAppExt {
    /// 게임 명령을 등록한다.
    fn register_command<C: Command>(&mut self) -> &mut Self;
}

impl CommandAppExt for App {
    fn register_command<C: Command>(&mut self) -> &mut Self {
        let registry = self.world_mut().resource_mut::<CommandRegistry>();
        if engine_diag::engine_ensure!(
            registry.is_some(),
            "register_command 전에 CommandPlugin(또는 DefaultPlugins)을 추가해야 합니다"
        ) && let Some(registry) = registry
        {
            registry.register::<C>();
        }
        self
    }
}

/// 명령 기능: 레지스트리·큐·저널을 넣고, 매 프레임 `Stage::Commands`에서 대기 중인 명령을 실행한다.
/// `--replay <저널>`이 있으면 기록된 프레임에 같은 명령을 다시 넣는다.
#[derive(Debug, Clone, Copy, Default)]
pub struct CommandPlugin;

impl Plugin for CommandPlugin {
    fn build(&self, app: &mut App) {
        let args = app
            .world()
            .resource::<AppArgs>()
            .cloned()
            .unwrap_or_default();
        let mut journal = Journal::new(args.journal_dir.clone());
        journal.set_header("seed", json!(args.seed));
        journal.set_header("clock", json!(if args.headless { "fixed" } else { "real" }));
        app.insert_resource(CommandRegistry::with_builtins())
            .insert_resource(CommandQueue::default())
            .insert_resource(journal)
            .add_systems(Stage::Commands, diag::finish_profile_capture)
            .add_systems(Stage::Commands, replay_frame_clock)
            .add_systems(Stage::Commands, queue::process_commands)
            .add_systems(Stage::First, record_frame_clock);
        if let Some(path) = &args.replay {
            match Replay::load(path) {
                Ok(replay) => {
                    tracing::info!(
                        path = %path.display(),
                        commands = replay.len(),
                        until_frame = replay.last_frame(),
                        "저널 재생 준비"
                    );
                    let recorded = replay.header("seed").and_then(Json::as_u64);
                    if let Some(seed) = recorded.filter(|&s| s != args.seed) {
                        tracing::warn!(
                            recorded = seed,
                            now = args.seed,
                            "저널을 기록할 때와 시드가 다릅니다 — 같은 결과를 보려면 --seed {seed}"
                        );
                    }
                    app.insert_resource(replay);
                }
                Err(error) => {
                    tracing::error!(path = %path.display(), %error, "저널을 읽을 수 없습니다");
                    engine_app::request_exit(app.world_mut(), engine_app::AppExit::Error(3));
                }
            }
        }
    }
}

/// `First`: 실제 시계로 도는 실행(창 모드)은 매 프레임 경과 시간을 저널에 남긴다 (재생이 같은 시간 흐름을 쓰도록).
fn record_frame_clock(
    time: engine_ecs::Res<Time>,
    clock: engine_ecs::Res<FrameClock>,
    mut journal: engine_ecs::ResMut<Journal>,
) {
    if clock.real {
        let micros = u64::try_from(clock.real_delta.as_micros()).unwrap_or(u64::MAX);
        journal.record_delta(time.frame(), micros);
    }
}

/// `Commands`: 재생 중이면 녹화된 경과 시간으로 이번 프레임을 진행한다. 마지막 프레임을 지나면 알린다
/// (원격 제어 중이면 일시정지 → 버그가 난 그 순간의 월드를 조사할 수 있다).
fn replay_frame_clock(world: &mut World) {
    let frame = world.resource::<Time>().map_or(0, Time::frame);
    let Some(replay) = world.resource_mut::<Replay>() else {
        return;
    };
    let delta = replay.take_data(frame, "dt").and_then(|v| v.as_u64());
    let ended = frame == replay.last_frame() + 1;
    if let (Some(micros), Some(clock)) = (delta, world.resource_mut::<FrameClock>()) {
        clock.replace_delta = Some(std::time::Duration::from_micros(micros));
    }
    if ended {
        let remote = world
            .resource::<AppArgs>()
            .is_some_and(|a| a.remote.is_some());
        tracing::info!(
            target: "command",
            last_frame = frame - 1,
            "저널 재생 끝{}",
            if remote { " — 일시정지 (원격 제어로 조사)" } else { "" }
        );
        if remote && let Some(time) = world.resource_mut::<Time>() {
            time.set_paused(true);
        }
    }
}

#[cfg(test)]
mod tests;
