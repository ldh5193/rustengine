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
    let file = engine_asset::AssetServer::resolve_path(ctx.world, path);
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
    /// 페이드 시간 (초, 나가기·들어오기 합)
    pub fade: Option<f32>,
    /// 파일을 백그라운드로 읽고 이미지를 미리 읽은 뒤 바꾼다
    pub background: Option<bool>,
    /// 읽는 동안 덧붙일 로딩 화면 씬
    pub loading_screen: Option<String>,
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
            let mut change =
                crate::SceneChange::to(self.path.clone()).fade(self.fade.unwrap_or(0.0));
            if self.background == Some(true) || self.loading_screen.is_some() {
                change = change.background(self.loading_screen.as_deref());
            }
            f.change(change);
        }
        Ok(
            json!({ "queued": self.path, "additive": additive, "fade": self.fade, "background": self.background }),
        )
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
        let fade = ctx
            .world
            .resource::<engine_graphics::ScreenFade>()
            .map_or(0.0, |f| f.alpha);
        let f = flow(ctx)?;
        let loading = f.loading.as_ref().map(|l| {
            json!({
                "path": l.change.path,
                "phase": l.phase.name(),
                "progress": l.progress,
                "background": l.change.background,
            })
        });
        Ok(json!({
            "loading": loading,
            "fade": fade,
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
        let count = crate::save_slot(ctx.world, &self.slot)
            .map_err(|e| CommandError::new(codes::IO, e.to_string()))?;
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
        let report = crate::load_slot_report(ctx.world, &self.slot).map_err(|e| {
            CommandError::new(codes::IO, e.to_string()).hint("save.list로 슬롯 이름 확인")
        })?;
        Ok(
            json!({ "slot": self.slot, "entities": report.entities, "version": report.version, "migrated": report.migrated }),
        )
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
