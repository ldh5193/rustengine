//! 보조 명령: 모양 표시, 기즈모 기준 축, 자동 저장, 문제 목록, 실행 중 보기, 배포 묶음, 빠른 열기.

use engine_command::{Access, Command, CommandContext, CommandError, Json, codes, json};
use engine_reflect::Reflect;
use engine_reflect::json::JsonValue;

use super::{run_action, select_then};
use crate::actions::{Action, apply_now};
use crate::doc::EditorDoc;
use crate::schema::EditorSchema;
use crate::viewport::{GizmoMode, GizmoSpace, HelperMode, collect_helpers};
use crate::{EditorState, autosave, live, problems, quick};

fn invalid(what: &str, got: &str, hint: &str) -> CommandError {
    CommandError::new(codes::INVALID_VALUE, format!("모르는 {what} `{got}`")).hint(hint)
}

/// 그림 없는 것(콜라이더·빛·카메라)의 모양 표시 범위를 바꾸고, 엔티티들의 모양(종류, 월드 좌표 상자)을 돌려준다.
#[derive(Reflect, Default)]
pub struct EditorHelpers {
    /// `off`·`selected`·`all` (설정 파일에 저장)
    show: Option<String>,
    /// 이 엔티티의 모양만 (비면 표시 범위에 든 것 모두)
    key: Option<String>,
}

impl Command for EditorHelpers {
    const NAME: &'static str = "editor.helpers";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        if let Some(show) = &self.show {
            let mode = HelperMode::parse(show)
                .ok_or_else(|| invalid("show", show, "off·selected·all 가운데 하나"))?;
            apply_now(ctx.world, Action::SetHelpers(mode));
        }
        let world = &*ctx.world;
        let (Some(doc), Some(state)) = (
            world.resource::<EditorDoc>(),
            world.resource::<EditorState>(),
        ) else {
            return Err(super::missing("EditorDoc"));
        };
        let keys = match self.key {
            Some(key) => vec![key],
            None => state.helper_keys(doc),
        };
        let schema = EditorSchema::of(world);
        let helpers: Vec<Json> = collect_helpers(world, doc, &schema, &keys)
            .iter()
            .map(|h| {
                let (min, max) = h.bounds().unwrap_or_default();
                json!({
                    "key": h.key,
                    "kind": h.kind,
                    "lines": h.lines.len(),
                    "min": [min.x, min.y, min.z],
                    "max": [max.x, max.y, max.z],
                })
            })
            .collect();
        Ok(json!({ "show": state.helpers.name(), "helpers": helpers }))
    }
}

/// 기즈모 종류와 기준 축(월드·로컬)을 바꾸고, `key`를 주면 그 엔티티를 기즈모 축으로 움직인다 (이동 = 거리, 회전 = 도, 크기 = 배율).
#[derive(Reflect, Default)]
pub struct EditorGizmo {
    /// `move`·`rotate`·`scale`
    mode: Option<String>,
    /// `world`·`local`
    space: Option<String>,
    /// 움직일 엔티티 키
    key: Option<String>,
    /// 축 (0 = X, 1 = Y, 2 = Z)
    axis: Option<u32>,
    /// 양 (이동 거리, 회전 각도(도), 크기 배율)
    amount: Option<f64>,
}

impl Command for EditorGizmo {
    const NAME: &'static str = "editor.gizmo";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let mode = match self.mode.as_deref() {
            None => None,
            Some("move") => Some(GizmoMode::Move),
            Some("rotate") => Some(GizmoMode::Rotate),
            Some("scale") => Some(GizmoMode::Scale),
            Some(other) => return Err(invalid("mode", other, "move·rotate·scale 가운데 하나")),
        };
        let space = match self.space.as_deref() {
            None => None,
            Some(text) => Some(
                GizmoSpace::parse(text)
                    .ok_or_else(|| invalid("space", text, "world·local 가운데 하나"))?,
            ),
        };
        let set = Action::SetGizmo { mode, space };
        let Some(key) = self.key else {
            return run_action(ctx, set);
        };
        apply_now(ctx.world, set);
        let axis = self.axis.unwrap_or(0).min(2) as usize;
        select_then(
            ctx,
            key,
            Action::Nudge {
                axis,
                amount: self.amount.unwrap_or(0.0),
            },
        )
    }
}

/// 자동 저장: `status`(상태)·`now`(지금 사본 쓰기)·`recover`(남은 사본으로 복구)·`discard`(사본 버리기). `interval`(초, 0 = 끔)을 주면 간격을 바꾼다.
#[derive(Reflect, Default)]
pub struct EditorAutosave {
    /// `status`·`now`·`recover`·`discard` (기본 `status`)
    op: Option<String>,
    /// 자동 저장 간격 (초, 0 = 끔)
    interval: Option<f32>,
}

impl Command for EditorAutosave {
    const NAME: &'static str = "editor.autosave";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        if let Some(interval) = self.interval {
            let mut settings = ctx
                .world
                .resource::<EditorState>()
                .map_or_default(|s| s.settings.clone());
            settings.autosave_secs = interval.clamp(0.0, 3600.0);
            apply_now(ctx.world, Action::SetSettings(settings));
        }
        let mut out = match self.op.as_deref().unwrap_or("status") {
            "status" => json!({}),
            "now" => run_action(ctx, Action::AutosaveNow)?,
            "recover" => run_action(ctx, Action::Recover(true))?,
            "discard" => run_action(ctx, Action::Recover(false))?,
            other => {
                return Err(invalid(
                    "op",
                    other,
                    "status·now·recover·discard 가운데 하나",
                ));
            }
        };
        out["autosave"] = autosave::status(ctx.world);
        Ok(out)
    }
}

/// 열린 씬의 문제 목록 (값 종류 오류, 없는 부모, 깨진 에셋 참조, 못 읽은 프리팹). `select`를 주면 그 문제의 엔티티를 고른다.
#[derive(Reflect, Default)]
pub struct EditorProblems {
    /// 고를 문제 번호 (0부터)
    select: Option<u32>,
}

impl Command for EditorProblems {
    const NAME: &'static str = "editor.problems";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        problems::refresh(ctx.world);
        let list = problems::to_json(ctx.world);
        let mut out = json!({});
        if let Some(index) = self.select {
            let key = list[index as usize]["key"].as_str().map(str::to_owned);
            let Some(key) = key else {
                return Err(CommandError::new(
                    codes::INVALID_VALUE,
                    format!("{index}번 문제가 없거나 엔티티의 문제가 아닙니다"),
                ));
            };
            apply_now(ctx.world, Action::Select(Some(key)));
            out = run_action(ctx, Action::FrameSelected)?;
        }
        out["count"] = json!(list.as_array().map_or(0, Vec::len));
        out["problems"] = list;
        Ok(out)
    }
}

/// 실행 중 보기 (Play 중인 게임, 씬 파일은 그대로): `list`(엔티티 목록)·`get`(`entity`를 골라 컴포넌트 값 읽기)·`set`(`component`의 `path` 필드를 `value`로).
#[derive(Reflect, Default)]
pub struct EditorLive {
    /// `list`·`get`·`set` (기본 `list`)
    op: Option<String>,
    /// 게임 엔티티 (이름, 씬 키, 또는 ID)
    entity: Option<String>,
    /// 컴포넌트 이름 (`set`)
    component: Option<String>,
    /// 필드 경로 (예: `translation.x`, 비면 컴포넌트 전체)
    path: Option<String>,
    /// 새 값 (`set`)
    value: Option<JsonValue>,
}

impl Command for EditorLive {
    const NAME: &'static str = "editor.live";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let need = |value: Option<String>, name: &str| {
            value.ok_or_else(|| {
                CommandError::new(codes::INVALID_ARGS, format!("{name}가 필요합니다"))
            })
        };
        let action = match self.op.as_deref().unwrap_or("list") {
            "list" => Action::LiveSelect(self.entity),
            "get" => Action::LiveSelect(Some(need(self.entity, "entity")?)),
            "set" => Action::LiveSet {
                entity: need(self.entity, "entity")?,
                component: need(self.component, "component")?,
                path: self.path.unwrap_or_default(),
                value: self.value.map_or_default(|v| v.0),
            },
            other => return Err(invalid("op", other, "list·get·set 가운데 하나")),
        };
        let mut out = run_action(ctx, action)?;
        out["live"] = live::to_json(ctx.world);
        Ok(out)
    }
}

/// 배포 묶음을 뒤에서 만든다 (`rengine package`). 진행은 `editor.state`의 `packaging`, 결과는 `package_ok`와 로그의 `[묶기]` 줄.
#[derive(Reflect, Default)]
pub struct EditorPackage {
    /// 출시용 (콘솔 창 없음 + 에셋 묶음 파일)
    ship: Option<bool>,
    /// 개발 빌드로 빠르게 (zip도 만들지 않는다)
    debug: Option<bool>,
}

action_command!(EditorPackage, "editor.package", |this| Action::Package {
    ship: this.ship == Some(true),
    debug: this.debug == Some(true),
});

/// 빠른 열기: 엔티티·에셋·에디터 동작을 이름 일부로 찾는다. `pick`을 주면 그 결과로 간다 (엔티티 선택, 씬 열기, 글 파일은 코드 편집기, 동작 실행).
#[derive(Reflect, Default)]
pub struct EditorQuickOpen {
    /// 찾을 글자 (이름 일부, 띄엄띄엄 쳐도 된다)
    query: String,
    /// 갈 결과 번호 (0부터)
    pick: Option<u32>,
}

impl Command for EditorQuickOpen {
    const NAME: &'static str = "editor.quick_open";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let world = &*ctx.world;
        let scenes = world
            .resource::<EditorState>()
            .map_or(&[][..], |s| s.scenes.as_slice());
        let assets = world
            .resource::<engine_asset::AssetServer>()
            .map(|s| s.index().iter().map(|e| e.path.as_str()));
        let paths = quick::files(assets.into_iter().flatten(), scenes);
        let found = ctx
            .world
            .resource::<EditorDoc>()
            .map_or_default(|doc| quick::search(doc, &paths, &self.query));
        let mut out = json!({});
        if let Some(pick) = self.pick {
            let item = found.get(pick as usize).ok_or_else(|| {
                CommandError::new(codes::INVALID_VALUE, format!("{pick}번 결과가 없습니다"))
            })?;
            for action in quick::open(item) {
                out = run_action(ctx, action)?;
            }
        }
        let results: Vec<Json> = found
            .iter()
            .map(|i| json!({ "kind": i.kind.name(), "label": i.label, "target": i.target }))
            .collect();
        out["results"] = json!(results);
        Ok(out)
    }
}
