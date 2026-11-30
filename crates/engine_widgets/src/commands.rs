//! `ui.*` 명령: AI가 게임 UI를 보고(`ui.tree`·`ui.hit`) 누른다(`ui.click`). UE Widget Reflector + 자동화 클릭.

use engine_command::{Access, Command, CommandContext, CommandError, Json, codes, json};
use engine_input::MouseButton;
use engine_reflect::Reflect;
use glam::Vec2;

use crate::{DrawnNode, UiScale, UiState};

fn state(ctx: &CommandContext<'_>) -> Result<UiState, CommandError> {
    ctx.world.resource::<UiState>().cloned().ok_or_else(|| {
        CommandError::new(codes::INTERNAL, "UiState가 없습니다 (WidgetsPlugin 필요)")
    })
}

fn node_json(state: &UiState, n: &DrawnNode) -> Json {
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
    out
}

/// 게임 UI 트리: 그린 노드(그리는 순서, 뒤가 위)의 키·사각형 `[x, y, w, h]`(UI 픽셀, 왼쪽 위 기준)·채운 글자·진행 막대·버튼 상태,
/// 바인딩 오류, 마지막 버튼 명령 결과. 지난 `PostUpdate` 배치 결과다.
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
            .map(|n| node_json(&state, n))
            .collect();
        Ok(json!({
            "screen": [state.screen.x, state.screen.y],
            "scale": scale,
            "nodes": nodes,
            "hovered": state.hovered.and_then(|e| state.node(e)).map(|n| n.label.clone()),
            "errors": state.errors,
            "last_command": state.last_command,
        }))
    }
}

/// 화면 점(UI 픽셀)에 있는 노드들 (위에 있는 것부터)과 그 점에서 누를 버튼.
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
            .filter(|n| n.rect.contains(point))
            .map(|n| node_json(&state, n))
            .collect();
        Ok(json!({
            "nodes": stack,
            "button": state.hit(point, true).map(|n| n.label.clone()),
        }))
    }
}

/// UI 노드를 클릭한다: 노드 가운데로 커서를 옮기고 마우스 왼쪽을 누른 뒤 뗀다 (`input.mouse`와 같은 합성 입력 —
/// 게임은 실제 클릭과 구분하지 못한다). 누름은 다음 프레임, 클릭(뗌)은 그다음 프레임에 처리되므로 `time_step {"frames": 2}` 뒤에 확인한다.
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
        // 가운데가 다른 노드에 가려 있으면 그 노드가 눌린다 — 알려 준다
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
