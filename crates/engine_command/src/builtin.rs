//! 기본 명령 (설계 §5.3): 메타, 시간, 월드, 엔티티, 로그.
//!
//! 구조체의 `///` 첫 줄이 `cmd.list`의 요약, 필드의 `///`가 인자 설명이 된다 — AI는 이 글을 읽고 명령을 고른다.

use std::collections::BTreeMap;
use std::path::PathBuf;

use engine_app::{AppExit, request_exit};
use engine_ecs::{Entity, Name, World};
use engine_reflect::Reflect;
use engine_reflect::json::{JsonValue, merge_json, set_path, to_json};
use engine_scene::{ComponentRegistration, SceneDoc, TypeRegistry, snapshot};
use engine_time::Time;
use serde_json::{Value as Json, json};

use crate::{
    Access, Command, CommandBarrier, CommandContext, CommandError, CommandRegistry, codes,
    describe_entity,
};

/// 기본 명령을 모두 등록한다.
pub fn register_all(registry: &mut CommandRegistry) {
    registry
        .register::<EngineInfo>()
        .register::<EngineExit>()
        .register::<CmdList>()
        .register::<CmdDescribe>()
        .register::<TimePause>()
        .register::<TimeResume>()
        .register::<TimeStep>()
        .register::<TimeScale>()
        .register::<WorldQuery>()
        .register::<WorldSnapshot>()
        .register::<WorldDiff>()
        .register::<EntityGet>()
        .register::<EntitySpawn>()
        .register::<EntityDespawn>()
        .register::<ComponentSet>()
        .register::<ComponentRemove>()
        .register::<EntitySetParent>()
        .register::<WorldTree>()
        .register::<SceneSave>()
        .register::<SceneLoad>()
        .register::<LogTail>()
        .register::<crate::diag::StatsFrame>()
        .register::<crate::diag::StatsSystems>()
        .register::<crate::diag::StatsSchedule>()
        .register::<crate::diag::JobsThreads>()
        .register::<crate::diag::StatsMemory>()
        .register::<crate::diag::ProfileCaptureCommand>();
}

fn time(world: &World) -> Result<&Time, CommandError> {
    world
        .resource::<Time>()
        .ok_or_else(|| CommandError::internal("Time 리소스가 없습니다"))
}

fn time_mut(world: &mut World) -> Result<&mut Time, CommandError> {
    world
        .resource_mut::<Time>()
        .ok_or_else(|| CommandError::internal("Time 리소스가 없습니다"))
}

fn time_state(time: &Time) -> Json {
    json!({
        "frame": time.frame(),
        "fixed_tick": time.fixed_tick(),
        "elapsed_secs": time.elapsed_secs(),
        "paused": time.is_paused(),
        "scale": time.scale(),
    })
}

fn types(world: &World) -> Result<&TypeRegistry, CommandError> {
    world
        .resource::<TypeRegistry>()
        .ok_or_else(|| CommandError::internal("TypeRegistry 리소스가 없습니다 (ScenePlugin 필요)"))
}

fn component<'r>(
    types: &'r TypeRegistry,
    name: &str,
) -> Result<&'r ComponentRegistration, CommandError> {
    types.get(name).ok_or_else(|| {
        let names: Vec<&str> = types.iter().map(ComponentRegistration::name).collect();
        CommandError::new(
            codes::UNKNOWN_COMPONENT,
            format!("`{name}` 컴포넌트가 등록돼 있지 않습니다"),
        )
        .hint(format!("등록된 컴포넌트: {}", names.join(", ")))
    })
}

fn component_names(world: &World, types: &TypeRegistry, entity: Entity) -> Vec<&'static str> {
    types
        .iter()
        .filter(|r| r.present(world, entity))
        .map(ComponentRegistration::name)
        .collect()
}

// ---------------------------------------------------------------- 메타

/// 엔진 상태 요약: 버전, 프레임, 시간, 엔티티 수, 이 빌드의 기능.
#[derive(Reflect, Default)]
pub struct EngineInfo;

impl Command for EngineInfo {
    const NAME: &'static str = "engine.info";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let world = &*ctx.world;
        let components = world
            .resource::<TypeRegistry>()
            .map_or(0, TypeRegistry::len);
        let headless = world
            .resource::<engine_app::AppArgs>()
            .is_some_and(|a| a.headless);
        Ok(json!({
            "engine": "rustengine",
            "version": env!("CARGO_PKG_VERSION"),
            "time": time_state(time(world)?),
            "entities": world.entity_count(),
            "registered_components": components,
            "commands": ctx.registry.len(),
            "headless": headless,
            "profiling": engine_diag::profile::enabled(),
        }))
    }
}

/// 엔진을 종료한다. 헤드리스에서는 다음 프레임이 끝난 뒤 프로세스가 끝난다.
#[derive(Reflect, Default)]
pub struct EngineExit {
    /// 종료 코드 (기본 0)
    code: Option<u8>,
}

impl Command for EngineExit {
    const NAME: &'static str = "engine.exit";
    const ACCESS: Access = Access::Destructive;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let exit = match self.code.unwrap_or(0) {
            0 => AppExit::Success,
            code => AppExit::Error(code),
        };
        request_exit(ctx.world, exit);
        Ok(json!({ "exit_code": exit.code(), "frame": ctx.frame() }))
    }
}

/// 사용할 수 있는 명령 목록 (이름, 위험 등급, 한 줄 요약).
#[derive(Reflect, Default)]
pub struct CmdList;

impl Command for CmdList {
    const NAME: &'static str = "cmd.list";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let commands: Vec<Json> = ctx
            .registry
            .iter()
            .map(|c| json!({ "name": c.name(), "access": c.access().as_str(), "summary": c.summary() }))
            .collect();
        Ok(json!({ "commands": commands }))
    }
}

/// 명령 하나의 전체 설명과 인자 JSON Schema.
#[derive(Reflect, Default)]
pub struct CmdDescribe {
    /// 명령 이름 (예: `time.step`)
    name: String,
}

impl Command for CmdDescribe {
    const NAME: &'static str = "cmd.describe";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let Some(entry) = ctx.registry.get(&self.name) else {
            return Err(CommandError::unknown_command(&self.name, ctx.registry));
        };
        Ok(json!({
            "name": entry.name(),
            "access": entry.access().as_str(),
            "description": entry.docs(),
            "params": entry.params_schema(),
        }))
    }
}

// ---------------------------------------------------------------- 시간

/// 게임 시간을 멈춘다. 프레임 번호·렌더·명령 처리는 계속된다.
#[derive(Reflect, Default)]
pub struct TimePause;

impl Command for TimePause {
    const NAME: &'static str = "time.pause";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let time = time_mut(ctx.world)?;
        time.set_paused(true);
        Ok(time_state(time))
    }
}

/// 멈춘 게임 시간을 다시 흐르게 한다.
#[derive(Reflect, Default)]
pub struct TimeResume;

impl Command for TimeResume {
    const NAME: &'static str = "time.resume";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let time = time_mut(ctx.world)?;
        time.set_paused(false);
        Ok(time_state(time))
    }
}

/// 멈춘 상태에서 N프레임만 진행한다 (프레임마다 고정 틱 1회). 진행이 끝날 때까지 다음 명령은 기다린다.
///
/// 멈춰 있지 않았다면 먼저 멈춘다. UE 대응: 에디터의 "Advance Single Frame".
#[derive(Reflect, Default)]
pub struct TimeStep {
    /// 진행할 프레임 수 (기본 1, 최대 10000)
    frames: Option<u32>,
}

impl Command for TimeStep {
    const NAME: &'static str = "time.step";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let frames = self.frames.unwrap_or(1).clamp(1, 10_000);
        let time = time_mut(ctx.world)?;
        let frame = time.frame();
        time.request_steps(frames);
        // 명령은 시간 갱신 전에 실행되므로 이번 프레임부터 진행된다: frame .. frame+n-1
        let until = frame + u64::from(time.pending_steps()) - 1;
        ctx.world
            .insert_resource(CommandBarrier { until_frame: until });
        Ok(json!({
            "paused": true,
            "steps": frames,
            "first_frame": frame,
            "last_frame": until,
            "note": format!("다음 명령은 프레임 {until}이 끝난 뒤 실행됩니다"),
        }))
    }
}

/// 게임 시간 배속 (1.0 = 실제 속도, 0.5 = 절반). 0~100.
#[derive(Reflect, Default)]
pub struct TimeScale {
    /// 배속
    scale: f64,
}

impl Command for TimeScale {
    const NAME: &'static str = "time.scale";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let time = time_mut(ctx.world)?;
        time.set_scale(self.scale);
        Ok(time_state(time))
    }
}

// ---------------------------------------------------------------- 월드

/// 조건에 맞는 엔티티 목록 (ID, 이름, 씬 키, 붙은 컴포넌트).
#[derive(Reflect, Default)]
pub struct WorldQuery {
    /// 모두 가져야 하는 컴포넌트 이름 (예: `["Health", "Poison"]`)
    with: Option<Vec<String>>,
    /// 하나라도 가지면 제외할 컴포넌트 이름
    without: Option<Vec<String>>,
    /// 이름에 이 글자가 들어간 엔티티만 (대소문자 무시)
    name: Option<String>,
    /// 최대 개수 (기본 100)
    limit: Option<u32>,
}

impl Command for WorldQuery {
    const NAME: &'static str = "world.query";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let world = &*ctx.world;
        let types = types(world)?;
        let with: Vec<&ComponentRegistration> = self
            .with
            .iter()
            .flatten()
            .map(|n| component(types, n))
            .collect::<Result<_, _>>()?;
        let without: Vec<&ComponentRegistration> = self
            .without
            .iter()
            .flatten()
            .map(|n| component(types, n))
            .collect::<Result<_, _>>()?;
        let needle = self.name.as_deref().map(str::to_lowercase);
        let limit = self.limit.unwrap_or(100) as usize;

        let mut matched = 0usize;
        let mut entities = Vec::new();
        let mut all: Vec<Entity> = world.iter_entities().collect();
        all.sort_unstable();
        for entity in all {
            let name_ok = needle.as_ref().is_none_or(|needle| {
                world
                    .get::<Name>(entity)
                    .is_some_and(|n| n.as_str().to_lowercase().contains(needle))
            });
            if name_ok
                && with.iter().all(|r| r.present(world, entity))
                && !without.iter().any(|r| r.present(world, entity))
            {
                matched += 1;
                if entities.len() < limit {
                    let mut summary = describe_entity(world, entity);
                    summary["components"] = json!(component_names(world, types, entity));
                    entities.push(summary);
                }
            }
        }
        Ok(json!({ "count": matched, "entities": entities }))
    }
}

/// 이름 붙인 월드 스냅숏 (world.snapshot의 `save_as` → world.diff의 `from`).
#[derive(Default)]
struct Snapshots(BTreeMap<String, SceneDoc>);

/// 월드 전체를 씬 텍스트(RON)로 덤프한다. 이름을 주면 나중에 world.diff로 비교할 수 있게 보관한다.
#[derive(Reflect, Default)]
pub struct WorldSnapshot {
    /// 이 이름으로 메모리에 보관 (world.diff의 `from`/`to`)
    save_as: Option<String>,
    /// 이 경로에 파일로 저장 (예: `saved/scenes/debug.scene.ron`). 주면 결과에 본문을 넣지 않는다
    path: Option<String>,
}

impl Command for WorldSnapshot {
    const NAME: &'static str = "world.snapshot";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let doc = snapshot(ctx.world, types(ctx.world)?);
        let text = doc.to_ron();
        let mut out = json!({ "entities": doc.entities.len(), "frame": ctx.frame() });
        if let Some(path) = &self.path {
            engine_platform::fs::write_output_file(&PathBuf::from(path), text.as_bytes())
                .map_err(|e| CommandError::new(codes::IO, format!("{path}: {e}")))?;
            out["path"] = json!(path);
        } else {
            out["ron"] = json!(text);
        }
        if let Some(name) = self.save_as {
            out["saved_as"] = json!(name);
            if ctx.world.resource::<Snapshots>().is_none() {
                ctx.world.insert_resource(Snapshots::default());
            }
            if let Some(snapshots) = ctx.world.resource_mut::<Snapshots>() {
                snapshots.0.insert(name, doc);
            }
        }
        Ok(out)
    }
}

/// 보관한 스냅숏과 지금 월드(또는 다른 스냅숏)를 필드 단위로 비교한다.
#[derive(Reflect, Default)]
pub struct WorldDiff {
    /// 기준 스냅숏 이름 (world.snapshot의 `save_as`)
    from: String,
    /// 비교 대상 스냅숏 이름. 없으면 지금 월드
    to: Option<String>,
}

impl Command for WorldDiff {
    const NAME: &'static str = "world.diff";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let world = &*ctx.world;
        let stored = world.resource::<Snapshots>();
        let find = |name: &str| {
            stored.and_then(|s| s.0.get(name)).ok_or_else(|| {
                let names: Vec<&str> = stored
                    .map_or_else(Vec::new, |s| s.0.keys().map(String::as_str).collect());
                CommandError::new(
                    codes::SNAPSHOT_NOT_FOUND,
                    format!("`{name}` 스냅숏이 없습니다"),
                )
                .hint(format!(
                    "world.snapshot {{\"save_as\": \"{name}\"}}로 먼저 저장하세요. 있는 스냅숏: [{}]",
                    names.join(", ")
                ))
            })
        };
        let before = find(&self.from)?;
        let current;
        let after = if let Some(to) = &self.to {
            find(to)?
        } else {
            current = snapshot(world, types(world)?);
            &current
        };
        let changes: Vec<Json> = engine_scene::diff::diff(before, after)
            .iter()
            .map(|c| {
                json!({
                    "op": c.op, "entity": c.entity, "path": c.path,
                    "before": c.before, "after": c.after, "text": c.to_string(),
                })
            })
            .collect();
        Ok(json!({ "count": changes.len(), "changes": changes }))
    }
}

// ---------------------------------------------------------------- 엔티티

/// 엔티티 하나의 모든 컴포넌트 값 (등록된 컴포넌트만), 부모, 자식.
#[derive(Reflect, Default)]
pub struct EntityGet {
    /// 이름, 씬 키(`hero/pet`), 또는 ID(`3v0`)
    entity: String,
}

impl Command for EntityGet {
    const NAME: &'static str = "entity.get";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let entity = ctx.resolve_entity(&self.entity)?;
        let world = &*ctx.world;
        let types = types(world)?;
        let mut components = serde_json::Map::new();
        for registration in types.iter() {
            if let Some(value) = registration.value_of(world, entity) {
                components.insert(
                    registration.name().to_owned(),
                    to_json(&value, registration.info()),
                );
            }
        }
        let mut out = describe_entity(world, entity);
        if let Some(parent) = world.parent(entity) {
            out["parent"] = describe_entity(world, parent);
        }
        let children: Vec<Json> = world
            .children(entity)
            .iter()
            .map(|&c| describe_entity(world, c))
            .collect();
        if !children.is_empty() {
            out["children"] = json!(children);
        }
        out["components"] = Json::Object(components);
        Ok(out)
    }
}

/// 엔티티를 만든다. 컴포넌트는 `{"Health": {"max": 50}}`처럼 주고, 빠진 필드는 기본값으로 채운다.
#[derive(Reflect, Default)]
pub struct EntitySpawn {
    /// 이름 (`Name` 컴포넌트)
    name: Option<String>,
    /// 컴포넌트 이름 → 값 (일부 필드만 적어도 됨)
    components: Option<JsonValue>,
}

impl Command for EntitySpawn {
    const NAME: &'static str = "entity.spawn";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let world = &mut *ctx.world;
        let types = world
            .remove_resource::<TypeRegistry>()
            .ok_or_else(|| CommandError::internal("TypeRegistry 리소스가 없습니다"))?;
        let result = spawn_with(world, &types, self);
        world.insert_resource(types);
        result
    }
}

fn spawn_with(
    world: &mut World,
    types: &TypeRegistry,
    args: EntitySpawn,
) -> Result<Json, CommandError> {
    let mut planned = Vec::new();
    match args.components.map(|c| c.0) {
        None | Some(Json::Null) => {}
        Some(Json::Object(map)) => {
            for (name, json) in map {
                let registration = component(types, &name)?;
                let mut value = registration.default_value().clone();
                merge_json(&mut value, registration.info(), &json)
                    .map_err(|e| CommandError::new(codes::INVALID_VALUE, format!("{name}.{e}")))?;
                planned.push((registration, value));
            }
        }
        Some(other) => {
            return Err(CommandError::new(
                codes::INVALID_ARGS,
                format!("components는 객체여야 합니다 ({other} 받음)"),
            )
            .hint("예: {\"Health\": {\"max\": 50}, \"Team\": \"Enemy\"}"));
        }
    }
    let entity = world.spawn_empty();
    if let Some(name) = args.name {
        world.insert(entity, Name::new(name));
    }
    for (registration, value) in &planned {
        if let Err(error) = registration.insert(world, entity, value) {
            world.despawn(entity);
            return Err(CommandError::new(
                codes::INVALID_VALUE,
                format!("{}: {error}", registration.name()),
            ));
        }
    }
    let mut out = describe_entity(world, entity);
    out["components"] = json!(component_names(world, types, entity));
    Ok(out)
}

/// 엔티티와 그 자손을 모두 삭제한다.
#[derive(Reflect, Default)]
pub struct EntityDespawn {
    /// 이름, 씬 키, 또는 ID
    entity: String,
}

impl Command for EntityDespawn {
    const NAME: &'static str = "entity.despawn";
    const ACCESS: Access = Access::Destructive;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let entity = ctx.resolve_entity(&self.entity)?;
        let summary = describe_entity(ctx.world, entity);
        let before = ctx.world.entity_count();
        ctx.world.despawn_recursive(entity);
        Ok(json!({ "despawned": summary, "removed_count": before - ctx.world.entity_count() }))
    }
}

/// 컴포넌트 값을 바꾼다. `path`로 필드 하나만(`max`, `items.0`), 없으면 `value` 객체의 필드만 덮어쓴다.
/// 엔티티에 그 컴포넌트가 없으면 기본값에서 시작해 새로 붙인다.
#[derive(Reflect, Default)]
pub struct ComponentSet {
    /// 이름, 씬 키, 또는 ID
    entity: String,
    /// 컴포넌트 이름 (예: `Health`)
    component: String,
    /// 필드 경로 (예: `max`). 없으면 컴포넌트 전체
    path: Option<String>,
    /// 새 값 (JSON). 경로가 없을 때 객체를 주면 적은 필드만 바뀐다
    value: JsonValue,
}

impl Command for ComponentSet {
    const NAME: &'static str = "component.set";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let entity = ctx.resolve_entity(&self.entity)?;
        let world = &mut *ctx.world;
        let types = world
            .remove_resource::<TypeRegistry>()
            .ok_or_else(|| CommandError::internal("TypeRegistry 리소스가 없습니다"))?;
        let result = set_component(world, &types, entity, &self);
        world.insert_resource(types);
        result
    }
}

fn set_component(
    world: &mut World,
    types: &TypeRegistry,
    entity: Entity,
    args: &ComponentSet,
) -> Result<Json, CommandError> {
    let registration = component(types, &args.component)?;
    let info = registration.info();
    let before = registration.value_of(world, entity);
    let mut value = before
        .clone()
        .unwrap_or_else(|| registration.default_value().clone());
    let path = args.path.as_deref().unwrap_or_default();
    let applied = if path.is_empty() {
        merge_json(&mut value, info, &args.value.0)
    } else {
        set_path(&mut value, info, path, &args.value.0)
    };
    applied.map_err(|e| {
        CommandError::new(codes::INVALID_VALUE, format!("{}.{e}", args.component)).hint(format!(
            "entity.get으로 현재 값을, cmd.describe나 rengine schema {}로 필드를 확인하세요",
            args.component
        ))
    })?;
    registration
        .insert(world, entity, &value)
        .map_err(|e| CommandError::new(codes::INVALID_VALUE, format!("{}: {e}", args.component)))?;
    Ok(json!({
        "entity": describe_entity(world, entity),
        "component": registration.name(),
        "added": before.is_none(),
        "before": before.map(|b| to_json(&b, info)),
        "after": to_json(&value, info),
    }))
}

/// 엔티티에서 컴포넌트를 뗀다.
#[derive(Reflect, Default)]
pub struct ComponentRemove {
    /// 이름, 씬 키, 또는 ID
    entity: String,
    /// 컴포넌트 이름
    component: String,
}

impl Command for ComponentRemove {
    const NAME: &'static str = "component.remove";
    const ACCESS: Access = Access::Destructive;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let entity = ctx.resolve_entity(&self.entity)?;
        let world = &mut *ctx.world;
        let types = world
            .remove_resource::<TypeRegistry>()
            .ok_or_else(|| CommandError::internal("TypeRegistry 리소스가 없습니다"))?;
        let removed = component(&types, &self.component).map(|r| r.remove(world, entity));
        world.insert_resource(types);
        if !removed? {
            return Err(CommandError::new(
                codes::COMPONENT_MISSING,
                format!("{entity}에 {} 컴포넌트가 없습니다", self.component),
            )
            .hint("entity.get으로 붙은 컴포넌트를 확인하세요"));
        }
        Ok(json!({ "entity": describe_entity(world, entity), "removed": self.component }))
    }
}

// ---------------------------------------------------------------- 계층

/// 부모를 바꾼다 (`parent`가 없으면 루트로). 순환이 생기면 거부한다.
#[derive(Reflect, Default)]
pub struct EntitySetParent {
    /// 이름, 씬 키, 또는 ID
    entity: String,
    /// 새 부모 (없으면 부모에서 떼어 루트로)
    parent: Option<String>,
}

impl Command for EntitySetParent {
    const NAME: &'static str = "entity.set_parent";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let child = ctx.resolve_entity(&self.entity)?;
        let Some(parent_name) = self.parent else {
            ctx.world.remove_parent(child);
            return Ok(json!({ "entity": describe_entity(ctx.world, child), "parent": null }));
        };
        let parent = ctx.resolve_entity(&parent_name)?;
        ctx.world.set_parent(child, parent).map_err(|e| {
            CommandError::new(codes::INVALID_VALUE, e.to_string())
                .hint("world.tree로 현재 계층을 확인하세요")
        })?;
        Ok(json!({
            "entity": describe_entity(ctx.world, child),
            "parent": describe_entity(ctx.world, parent),
        }))
    }
}

/// 엔티티 계층 트리 (루트부터). 사람이 읽는 `text`와 구조화된 `roots`를 함께 돌려준다.
#[derive(Reflect, Default)]
pub struct WorldTree {
    /// 이 엔티티 아래만 (없으면 전체)
    root: Option<String>,
}

fn tree_node(world: &World, entity: Entity, depth: usize, text: &mut String) -> Json {
    let mut node = describe_entity(world, entity);
    let label = world.get::<Name>(entity).map_or_else(
        || entity.to_string(),
        |n| format!("{} ({entity})", n.as_str()),
    );
    text.push_str(&"  ".repeat(depth));
    text.push_str(&label);
    text.push('\n');
    let children: Vec<Json> = world
        .children(entity)
        .iter()
        .map(|&c| tree_node(world, c, depth + 1, text))
        .collect();
    if !children.is_empty() {
        node["children"] = json!(children);
    }
    node
}

impl Command for WorldTree {
    const NAME: &'static str = "world.tree";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let roots: Vec<Entity> = if let Some(root) = &self.root {
            vec![ctx.resolve_entity(root)?]
        } else {
            let mut roots: Vec<Entity> = ctx
                .world
                .iter_entities()
                .filter(|&e| ctx.world.parent(e).is_none())
                .collect();
            roots.sort_unstable();
            roots
        };
        let mut text = String::new();
        let nodes: Vec<Json> = roots
            .iter()
            .map(|&r| tree_node(ctx.world, r, 0, &mut text))
            .collect();
        Ok(json!({ "text": text, "roots": nodes }))
    }
}

// ---------------------------------------------------------------- 씬

/// 지금 월드를 씬 파일(RON)로 저장한다 (등록된 컴포넌트만, 기본값은 생략).
#[derive(Reflect, Default)]
pub struct SceneSave {
    /// 저장 경로 (예: `assets/scenes/debug.scene.ron`)
    path: String,
}

impl Command for SceneSave {
    const NAME: &'static str = "scene.save";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        engine_scene::save_scene_file(ctx.world, &PathBuf::from(&self.path))
            .map_err(|e| CommandError::new(codes::IO, e))?;
        Ok(json!({ "path": self.path, "frame": ctx.frame() }))
    }
}

/// 씬 파일을 불러와 엔티티를 만든다. `replace`면 먼저 씬에서 온 엔티티(씬 키가 있는 것)를 지운다.
#[derive(Reflect, Default)]
pub struct SceneLoad {
    /// 씬 경로 (예: `assets/scenes/dodge.scene.ron`)
    path: String,
    /// 기존 씬 엔티티를 지우고 불러오기 (기본 false: 추가)
    replace: Option<bool>,
}

impl Command for SceneLoad {
    const NAME: &'static str = "scene.load";
    const ACCESS: Access = Access::Destructive;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let mut removed = 0;
        if self.replace.unwrap_or(false) {
            let roots: Vec<Entity> = ctx
                .world
                .query::<(Entity, &engine_scene::SceneKey)>()
                .map(|(e, _)| e)
                .collect();
            for entity in roots {
                if ctx.world.contains(entity) {
                    let before = ctx.world.entity_count();
                    ctx.world.despawn_recursive(entity);
                    removed += before - ctx.world.entity_count();
                }
            }
        }
        let report =
            engine_scene::load_scene_file(ctx.world, &PathBuf::from(&self.path)).map_err(|e| {
                CommandError::new(codes::INVALID_VALUE, e)
                    .hint("rengine asset check로 씬 파일을 검사하세요")
            })?;
        Ok(json!({
            "path": self.path,
            "spawned": report.entities.len(),
            "removed": removed,
            "warnings": report.warnings,
        }))
    }
}

// ---------------------------------------------------------------- 로그

/// 최근 로그 (메모리 링버퍼, 최대 1024줄). 레벨·대상·프레임·글자로 거른다.
#[derive(Reflect, Default)]
pub struct LogTail {
    /// 최대 줄 수 (기본 50)
    n: Option<u32>,
    /// 이 레벨 이상만: `error`, `warn`, `info`, `debug`, `trace`
    level: Option<String>,
    /// 대상(모듈 경로)이 이 글자로 시작하는 것만 (예: `scene_demo`, `command`)
    target: Option<String>,
    /// 이 프레임 이후만 (포함)
    since_frame: Option<u64>,
    /// 메시지나 필드에 이 글자가 들어간 것만
    contains: Option<String>,
}

fn level_rank(level: &str) -> u8 {
    match level.to_ascii_uppercase().as_str() {
        "ERROR" => 5,
        "WARN" => 4,
        "INFO" => 3,
        "DEBUG" => 2,
        _ => 1,
    }
}

impl Command for LogTail {
    const NAME: &'static str = "log.tail";
    const ACCESS: Access = Access::Read;

    fn run(self, _ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let n = self.n.unwrap_or(50).min(1024) as usize;
        let min_level = self.level.as_deref().map_or(0, level_rank);
        let mut logs: Vec<Json> = engine_diag::recent_logs(1024)
            .into_iter()
            .filter(|r| level_rank(r.level) >= min_level)
            .filter(|r| {
                self.target
                    .as_ref()
                    .is_none_or(|t| r.target.starts_with(t.as_str()))
            })
            .filter(|r| self.since_frame.is_none_or(|f| r.frame >= f))
            .filter(|r| {
                self.contains.as_ref().is_none_or(|needle| {
                    r.message.contains(needle.as_str())
                        || Json::Object(r.fields.clone())
                            .to_string()
                            .contains(needle.as_str())
                })
            })
            .filter_map(|r| serde_json::to_value(r).ok())
            .collect();
        let skip = logs.len().saturating_sub(n);
        logs.drain(..skip);
        Ok(json!({ "count": logs.len(), "logs": logs }))
    }
}
