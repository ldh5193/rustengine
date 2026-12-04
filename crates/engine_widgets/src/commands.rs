//! `ui.*` 명령: 게임 UI 조회·히트 테스트·클릭.

use engine_command::{Access, Command, CommandContext, CommandError, Json, codes, json};
use engine_input::MouseButton;
use engine_reflect::Reflect;
use glam::Vec2;

use engine_ecs::World;

use crate::controls::{ControlValue, UiDropdown};
use crate::{DrawnNode, UiScale, UiState};

fn state(ctx: &CommandContext<'_>) -> Result<UiState, CommandError> {
    ctx.world.resource::<UiState>().cloned().ok_or_else(|| {
        CommandError::new(codes::INTERNAL, "UiState가 없습니다 (WidgetsPlugin 필요)")
    })
}

fn node_json(world: &World, state: &UiState, n: &DrawnNode) -> Json {
    let mut out = json!({
        "entity": n.entity.to_string(),
        "key": n.label,
        "rect": [n.rect.min.x, n.rect.min.y, n.rect.size.x, n.rect.size.y],
    });
    if let Some(parent) = n.parent.and_then(|p| state.node(p)) {
        out["parent"] = json!(parent.label);
    }
    if let Some(text) = &n.text {
        out["text"] = json!(text);
    }
    if let Some(p) = n.progress {
        out["progress"] = json!(p);
    }
    if n.button {
        out["button"] = json!({
            "hovered": state.hovered == Some(n.entity),
            "pressed": state.pressed == Some(n.entity),
        });
    }
    if n.focusable {
        out["focused"] = json!(state.focused == Some(n.entity));
    }
    if let Some(c) = n.clip {
        out["clip"] = json!([c.min.x, c.min.y, c.size.x, c.size.y]);
    }
    if let Some(v) = crate::controls::value_json(world, n.entity) {
        out["value"] = v;
    }
    if let Some((_, overflow)) = n.scroll {
        out["overflow"] = json!(overflow);
    }
    out
}

/// 키보드·게임패드 포커스를 옮긴다 (`node`를 빼면 포커스를 푼다).
#[derive(Reflect, Default)]
pub struct UiFocus {
    /// 포커스를 줄 노드 (이름·씬 키·ID, `focusable` 버튼이나 글자 입력 칸)
    node: Option<String>,
}

impl Command for UiFocus {
    const NAME: &'static str = "ui.focus";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let entity = match &self.node {
            Some(text) => Some(ctx.resolve_entity(text)?),
            None => None,
        };
        let state = ctx
            .world
            .resource_mut::<UiState>()
            .ok_or_else(|| CommandError::new(codes::INTERNAL, "UiState가 없습니다"))?;
        if let Some(e) = entity
            && !state.node(e).is_some_and(|n| n.focusable)
        {
            return Err(CommandError::new(
                codes::INVALID_ARGS,
                "포커스를 받을 수 없는 노드입니다",
            )
            .hint("UiButton.focusable: true 또는 UiTextInput이 있고 이번 프레임에 그려진 노드여야 합니다"));
        }
        state.focused = entity;
        Ok(json!({ "focused": self.node }))
    }
}

/// 글자 입력 칸에 포커스를 주고 글자를 입력한다 (실제 키 입력과 같은 경로, 다음 프레임에 들어감). `submit`이면 Enter도.
#[derive(Reflect, Default)]
pub struct UiType {
    /// 글자 입력 칸 (이름·씬 키·ID)
    node: String,
    /// 입력할 글자
    text: String,
    /// 입력 뒤 Enter로 확정 (한 프레임 뒤)
    submit: Option<bool>,
}

impl Command for UiType {
    const NAME: &'static str = "ui.type";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let entity = ctx.resolve_entity(&self.node)?;
        if !ctx.world.has::<crate::UiTextInput>(entity) {
            return Err(CommandError::new(
                codes::COMPONENT_MISSING,
                format!("{}에 UiTextInput이 없습니다", self.node),
            ));
        }
        if let Some(state) = ctx.world.resource_mut::<UiState>() {
            state.focused = Some(entity);
        }
        let chars = engine_input::synthesize_text(ctx.world, &self.text)?;
        if self.submit == Some(true) {
            engine_input::synthesize_tap(ctx.world, engine_input::KeyCode::Enter)?;
        }
        Ok(
            json!({ "node": self.node, "chars": chars, "submit": self.submit == Some(true), "note": "글자는 다음 프레임에 들어간다 (time_step 1~2)" }),
        )
    }
}

/// 게임 UI 트리: 노드 키·사각형 `[x, y, w, h]`(UI 픽셀)·글자·진행 비율·버튼 상태, 바인딩 오류, 마지막 버튼 명령 결과.
#[derive(Reflect, Default)]
pub struct UiTree {
    /// 이 노드와 그 아래만 (이름·씬 키·ID)
    entity: Option<String>,
}

impl Command for UiTree {
    const NAME: &'static str = "ui.tree";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let state = state(ctx)?;
        let scale = ctx.world.resource::<UiScale>().map_or(1.0, |s| s.0);
        let root = match &self.entity {
            Some(text) => Some(ctx.resolve_entity(text)?),
            None => None,
        };
        let under = |n: &DrawnNode| -> bool {
            let Some(root) = root else {
                return true;
            };
            let mut at = Some(n.entity);
            while let Some(e) = at {
                if e == root {
                    return true;
                }
                at = state.node(e).and_then(|n| n.parent);
            }
            false
        };
        let nodes: Vec<Json> = state
            .nodes
            .iter()
            .filter(|n| under(n))
            .map(|n| node_json(ctx.world, &state, n))
            .collect();
        Ok(json!({
            "screen": [state.screen.x, state.screen.y],
            "scale": scale,
            "nodes": nodes,
            "hovered": state.hovered.and_then(|e| state.node(e)).map(|n| n.label.clone()),
            "focused": state.focused.and_then(|e| state.node(e)).map(|n| n.label.clone()),
            "submitted": state.submitted.iter().map(|(_, t)| t.clone()).collect::<Vec<_>>(),
            "open": state.open.as_ref().and_then(|o| state.node(o.entity)).map(|n| n.label.clone()),
            "errors": state.errors,
            "last_command": state.last_command,
        }))
    }
}

/// 화면 점(UI 픽셀)에 있는 노드들(위에 있는 것부터)과 누를 버튼.
#[derive(Reflect, Default)]
pub struct UiHit {
    /// x (UI 픽셀, 왼쪽 기준)
    x: f32,
    /// y (UI 픽셀, 위쪽 기준)
    y: f32,
}

impl Command for UiHit {
    const NAME: &'static str = "ui.hit";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let state = state(ctx)?;
        let point = Vec2::new(self.x, self.y);
        let stack: Vec<Json> = state
            .nodes
            .iter()
            .rev()
            .filter(|n| n.shows(point))
            .map(|n| node_json(ctx.world, &state, n))
            .collect();
        Ok(json!({
            "nodes": stack,
            "button": state.hit(point, true).map(|n| n.label.clone()),
        }))
    }
}

/// UI 노드를 합성 마우스로 클릭한다.
/// 누름은 다음 프레임, 클릭은 그다음 프레임에 처리되므로 `time_step {"frames": 2}` 뒤에 확인한다.
#[derive(Reflect, Default)]
pub struct UiClick {
    /// 누를 노드 (이름·씬 키·ID)
    node: String,
}

impl Command for UiClick {
    const NAME: &'static str = "ui.click";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let entity = ctx.resolve_entity(&self.node)?;
        let state = state(ctx)?;
        let Some(node) = state.node(entity) else {
            return Err(CommandError::new(
                codes::INVALID_ARGS,
                format!("`{}`는 이번 프레임에 그려진 UI 노드가 아닙니다", self.node),
            )
            .hint("ui_tree로 그려진 노드와 키를 확인하세요 (UiNode.visible, 부모의 visible)"));
        };
        let center = node.rect.center();
        let topmost = state.hit(center, true).map(|n| n.entity);
        if !node.button {
            tracing::debug!(node = %node.label, "버튼이 아닌 노드 클릭");
        }
        let scale = ctx.world.resource::<UiScale>().map_or(1.0, |s| s.0);
        engine_input::synthesize_click(ctx.world, center * scale, MouseButton::Left)?;
        let mut out = json!({
            "node": node.label,
            "at": [center.x, center.y],
            "button": node.button,
            "note": "누름은 다음 프레임, 클릭은 그다음 프레임 (time_step 2)",
        });
        if topmost.is_some() && topmost != Some(entity) {
            out["covered_by"] = json!(topmost.and_then(|e| state.node(e)).map(|n| n.label.clone()));
        }
        Ok(out)
    }
}

/// 값 위젯을 사람이 조작한 것처럼 바꾼다 (묶인 게임 값과 명령까지): 슬라이더 `number`, 토글 `on`, 드롭다운 `option`(글자) 또는 `number`(번호).
#[derive(Reflect, Default)]
pub struct UiSet {
    /// 위젯 (이름·씬 키·ID)
    node: String,
    /// 슬라이더 값 또는 드롭다운 번호
    number: Option<f32>,
    /// 토글 값
    on: Option<bool>,
    /// 드롭다운에서 고를 글자
    option: Option<String>,
}

impl Command for UiSet {
    const NAME: &'static str = "ui.set";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let entity = ctx.resolve_entity(&self.node)?;
        let value = if let Some(text) = &self.option {
            let options = ctx
                .world
                .get::<UiDropdown>(entity)
                .map(|d| d.options.clone())
                .ok_or_else(|| {
                    CommandError::new(codes::COMPONENT_MISSING, "`option`은 드롭다운에만")
                })?;
            let index = options.iter().position(|o| o == text).ok_or_else(|| {
                CommandError::new(codes::INVALID_VALUE, format!("목록에 `{text}`가 없습니다"))
                    .hint(format!("목록: {options:?}"))
            })?;
            ControlValue::Choice(u32::try_from(index).unwrap_or(u32::MAX))
        } else if let Some(on) = self.on {
            ControlValue::Bool(on)
        } else if let Some(n) = self.number {
            if ctx.world.has::<UiDropdown>(entity) {
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "번호"
                )]
                let index = n.max(0.0).round() as u32;
                ControlValue::Choice(index)
            } else {
                ControlValue::Number(n)
            }
        } else {
            return Err(CommandError::new(
                codes::INVALID_ARGS,
                "number·on·option 중 하나를 주세요",
            ));
        };
        let changed = crate::controls::set_value_in(ctx.world, Some(ctx.registry), entity, &value)
            .map_err(|e| CommandError::new(codes::INVALID_VALUE, e))?;
        Ok(json!({
            "node": self.node,
            "changed": changed,
            "value": crate::controls::value_json(ctx.world, entity),
        }))
    }
}

/// 로캘을 바꾼다 (코드 `ko`·`en` 또는 표 이름 `한국어`). UI 글자의 `{@키}`가 다음 배치부터 바뀐다.
#[derive(Reflect, Default)]
pub struct LocaleSet {
    /// 로캘 코드 또는 이름
    locale: String,
}

impl Command for LocaleSet {
    const NAME: &'static str = "locale.set";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let loc = ctx
            .world
            .resource_mut::<crate::Localization>()
            .ok_or_else(|| CommandError::new(codes::INTERNAL, "Localization이 없습니다"))?;
        if !loc.set_locale(&self.locale) && loc.locale != self.locale {
            let known: Vec<String> = loc
                .tables
                .values()
                .map(|t| format!("{} ({})", t.locale, t.name))
                .collect();
            return Err(CommandError::new(
                codes::INVALID_VALUE,
                format!("로캘 `{}`가 없습니다", self.locale),
            )
            .hint(format!("있는 로캘: {known:?} (assets/**/*.strings.ron)")));
        }
        Ok(json!({ "locale": loc.locale }))
    }
}

/// 다국어 상태: 지금 로캘, 표(로캘·이름·키 수·파일), 빠진 키, 표 오류. `key`를 주면 그 글자도.
#[derive(Reflect, Default)]
pub struct LocaleStatus {
    /// 찾아볼 키
    key: Option<String>,
}

impl Command for LocaleStatus {
    const NAME: &'static str = "locale.status";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let loc = ctx
            .world
            .resource::<crate::Localization>()
            .ok_or_else(|| CommandError::new(codes::INTERNAL, "Localization이 없습니다"))?;
        let tables: Vec<Json> = loc
            .tables
            .values()
            .map(|t| json!({ "locale": t.locale, "name": t.name, "keys": t.strings.len(), "path": t.path }))
            .collect();
        let missing: Vec<Json> = loc
            .missing
            .iter()
            .map(|(l, k)| json!({ "locale": l, "key": k }))
            .collect();
        Ok(json!({
            "locale": loc.locale,
            "tables": tables,
            "missing": missing,
            "errors": loc.errors,
            "text": self.key.as_deref().map(|k| loc.get(k)),
        }))
    }
}
