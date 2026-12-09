//! 키보드 단축키: 편집 동작과 도구 전환.

use engine_ui::egui;

use crate::EditorState;
use crate::actions::Action;
use crate::viewport::GizmoMode;

/// 편집 단축키(Undo·Redo·저장·복제·지우기·맞추기)를 동작으로 쌓는다.
pub(super) fn global(ctx: &egui::Context, state: &EditorState, actions: &mut Vec<Action>) {
    if ctx.memory(|m| m.focused().is_some()) {
        return;
    }
    ctx.input_mut(|input| {
        let ctrl = egui::Modifiers::COMMAND;
        if input.consume_key(ctrl | egui::Modifiers::SHIFT, egui::Key::Z)
            || input.consume_key(ctrl, egui::Key::Y)
        {
            actions.push(Action::Redo);
        }
        if input.consume_key(ctrl, egui::Key::Z) {
            actions.push(Action::Undo);
        }
        if input.consume_key(ctrl, egui::Key::S) {
            actions.push(Action::Save(None));
        }
        if input.consume_key(ctrl, egui::Key::D) {
            actions.push(Action::DuplicateSelected);
        }
        if state.selected.is_some() && input.consume_key(egui::Modifiers::NONE, egui::Key::Delete) {
            actions.push(Action::DeleteSelected);
        }
        if input.consume_key(egui::Modifiers::NONE, egui::Key::F) {
            actions.push(Action::FrameSelected);
        }
    });
}

/// 도구 단축키(W·E·R 기즈모, B 지형 붓, T 타일 붓)로 상태를 바꾼다.
pub(super) fn tools(ctx: &egui::Context, state: &mut EditorState) {
    if !ctx.memory(|m| m.focused().is_some()) {
        ctx.input(|i| {
            if i.key_pressed(egui::Key::W) && !i.modifiers.command {
                state.gizmo = GizmoMode::Move;
            }
            if i.key_pressed(egui::Key::E) {
                state.gizmo = GizmoMode::Rotate;
            }
            if i.key_pressed(egui::Key::B) {
                state.terrain_brush = match state.terrain_brush {
                    Some(_) => None,
                    None => Some(crate::terrain_tool::TerrainBrush::default()),
                };
            }
            if i.key_pressed(egui::Key::T) {
                state.tile_brush = match state.tile_brush {
                    Some(_) => None,
                    None => Some(crate::TileBrush {
                        layer: 0,
                        symbol: '#',
                        mode: crate::BrushMode::Point,
                        anchor: None,
                    }),
                };
            }
            if i.key_pressed(egui::Key::R) {
                state.gizmo = GizmoMode::Scale;
            }
        });
    }
}
