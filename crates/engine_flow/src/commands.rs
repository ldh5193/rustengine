//! `scene.*`·`state.*`·`save.*` 명령.

use engine_command::{Access, Command, CommandContext, CommandError, codes};
use engine_reflect::Reflect;
use serde_json::{Value as Json, json};

use crate::{GameState, SceneFlow};

fn flow<'a>(ctx: &'a mut CommandContext<'_>) -> Result<&'a mut SceneFlow, CommandError> {
    ctx.world
        .resource_mut::<SceneFlow>()
        .ok_or_else(|| CommandError::new(codes::INTERNAL, "SceneFlow가 없습니다 (FlowPlugin)"))
}

fn exists(ctx: &CommandContext<'_>, path: &str) -> Result<(), CommandError> {
    let file = crate::asset_path(ctx.world, path);
    if engine_platform::fs::exists(&file) {
        Ok(())
    } else {
        Err(
            CommandError::new(codes::INVALID_VALUE, format!("씬 {path}이 없습니다"))
                .hint("에셋 폴더 기준 경로 (예: scenes/dodge.scene.ron)"),
        )
    }
}

/// 씬을 바꾼다 (`Persistent`는 남김). `additive`면 지금 씬에 덧붙인다. 이번 프레임 끝에 처리.
#[derive(Reflect, Default)]
pub struct SceneLoad {
    /// 에셋 폴더 기준 경로
    pub path: String,
    /// 덧붙이기
    pub additive: Option<bool>,
}

impl Command for SceneLoad {
    const NAME: &'static str = "scene.load";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        exists(ctx, &self.path)?;
        let additive = self.additive.unwrap_or(false);
        let f = flow(ctx)?;
        if additive {
            f.add(self.path.clone());
        } else {
            f.load(self.path.clone());
        }
        Ok(json!({ "queued": self.path, "additive": additive }))
    }
}

/// 덧붙인 씬을 뺀다.
#[derive(Reflect, Default)]
pub struct SceneUnload {
    /// 덧붙인 씬 경로
    pub path: String,
}

impl Command for SceneUnload {
    const NAME: &'static str = "scene.unload";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        flow(ctx)?.unload(self.path.clone());
        Ok(json!({ "queued": self.path }))
    }
}

/// 지금 씬·덧붙인 씬·마지막 오류·게임 상태.
#[derive(Reflect, Default)]
pub struct SceneStatus {}

impl Command for SceneStatus {
    const NAME: &'static str = "scene.status";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let state = ctx
            .world
            .resource::<GameState>()
            .map(|s| s.get().to_owned());
        let f = flow(ctx)?;
        Ok(json!({
            "current": f.current,
            "added": f.added.iter().map(|(k, v)| json!({ "path": k, "entities": v.len() })).collect::<Vec<_>>(),
            "error": f.error,
            "state": state,
        }))
    }
}

/// 게임 상태를 바꾼다 (다음 프레임 시작에 적용, 그 프레임에 `just_entered`).
#[derive(Reflect, Default)]
pub struct StateSet {
    /// 상태 이름 (예: play)
    pub name: String,
}

impl Command for StateSet {
    const NAME: &'static str = "state.set";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let state = ctx
            .world
            .resource_mut::<GameState>()
            .ok_or_else(|| CommandError::new(codes::INTERNAL, "GameState가 없습니다"))?;
        state.set(self.name.clone());
        Ok(json!({ "next": self.name, "current": state.get() }))
    }
}

/// 지금 게임 상태와 바로 전 상태.
#[derive(Reflect, Default)]
pub struct StateGet {}

impl Command for StateGet {
    const NAME: &'static str = "state.get";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let state = ctx
            .world
            .resource::<GameState>()
            .cloned()
            .unwrap_or_default();
        Ok(json!({ "current": state.get(), "previous": state.previous() }))
    }
}

/// `Saved` 엔티티를 슬롯에 쓴다 (`saved/saves/<slot>.save.ron`).
#[derive(Reflect, Default)]
pub struct SaveWrite {
    /// 슬롯 이름 (글자·숫자·`_`·`-`)
    pub slot: String,
}

impl Command for SaveWrite {
    const NAME: &'static str = "save.write";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let count =
            crate::save_slot(ctx.world, &self.slot).map_err(|e| CommandError::new(codes::IO, e))?;
        Ok(json!({ "slot": self.slot, "entities": count }))
    }
}

/// 슬롯을 읽어 같은 씬 키의 엔티티에 값을 넣는다 (없는 엔티티는 만든다).
#[derive(Reflect, Default)]
pub struct SaveRead {
    /// 슬롯 이름
    pub slot: String,
}

impl Command for SaveRead {
    const NAME: &'static str = "save.read";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let count = crate::load_slot(ctx.world, &self.slot)
            .map_err(|e| CommandError::new(codes::IO, e).hint("save.list로 슬롯 이름 확인"))?;
        Ok(json!({ "slot": self.slot, "entities": count }))
    }
}

/// 저장 슬롯 목록.
#[derive(Reflect, Default)]
pub struct SaveList {}

impl Command for SaveList {
    const NAME: &'static str = "save.list";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        Ok(json!({ "slots": crate::list_slots(ctx.world) }))
    }
}
