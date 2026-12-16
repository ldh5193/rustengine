//! 키보드 단축키: 편집 동작과 도구 전환.

use engine_ui::egui;

use crate::actions::Action;
use crate::doc::EditorDoc;
use crate::viewport::{GizmoMode, GizmoSpace};
use crate::{Dialog, EditorState};

/// 단축키 목록 (키, 하는 일).
pub(super) const HELP: &[(&str, &str)] = &[
    ("Ctrl+S / Ctrl+Shift+S", "저장 / 다른 이름으로 저장"),
    ("Ctrl+N", "새 씬"),
    ("Ctrl+Z / Ctrl+Y", "되돌리기 / 다시 하기"),
    (
        "Ctrl+C / Ctrl+X / Ctrl+V",
        "엔티티 복사 / 잘라내기 / 붙여넣기",
    ),
    ("Ctrl+D / Delete", "복제 / 지우기"),
    ("F2", "엔티티 키 바꾸기"),
    ("F", "선택한 엔티티에 카메라 맞추기"),
    ("W / E / R", "이동 / 회전 / 크기 기즈모"),
    ("X", "기즈모 기준 축: 월드 ↔ 로컬"),
    ("Ctrl+P", "빠른 열기 (엔티티·에셋·동작 찾기)"),
    ("Ctrl+끌기", "기즈모 스냅 (스냅 메뉴에서 늘 켜기)"),
    ("빈 곳 끌기", "사각형 선택 (Shift = 더하기)"),
    ("오른쪽 끌기 + WASD·QE", "3D 날아다니기 (Shift = 빠르게)"),
    ("가운데 끌기 / 휠", "카메라 옮기기 / 확대·축소"),
    ("B / T", "지형 붓 / 타일 붓"),
    ("F1", "이 목록"),
];

/// 편집 단축키(Undo·Redo·저장·복사·붙여넣기·복제·지우기·맞추기)를 동작으로 쌓는다.
pub(super) fn global(
    ctx: &egui::Context,
    doc: &EditorDoc,
    state: &mut EditorState,
    actions: &mut Vec<Action>,
) {
    if ctx.memory(|m| m.focused().is_some()) || state.dialog.is_some() {
        return;
    }
    ctx.input_mut(|input| {
        let ctrl = egui::Modifiers::COMMAND;
        for event in &input.events {
            match event {
                egui::Event::Copy => actions.push(Action::Copy),
                egui::Event::Cut => actions.push(Action::Cut),
                egui::Event::Paste(_) => actions.push(Action::Paste),
                _ => {}
            }
        }
        if input.consume_key(ctrl | egui::Modifiers::SHIFT, egui::Key::S) {
            state.dialog = Some(Dialog::SaveAs(super::dialogs::save_as_default(doc)));
        }
        if input.consume_key(ctrl, egui::Key::P) {
            state.dialog = Some(Dialog::QuickOpen(String::new(), 0));
        }
        if input.consume_key(ctrl, egui::Key::N) {
            actions.push(Action::Guarded(Box::new(Action::New)));
        }
        if input.consume_key(egui::Modifiers::NONE, egui::Key::F1) {
            state.dialog = Some(Dialog::Shortcuts);
        }
        if let Some(key) = state.selected.clone()
            && input.consume_key(egui::Modifiers::NONE, egui::Key::F2)
        {
            state.renaming = Some((key.clone(), key));
        }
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
    let flying = ctx.input(|i| i.pointer.secondary_down());
    if !flying && state.dialog.is_none() && !ctx.memory(|m| m.focused().is_some()) {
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
            if i.key_pressed(egui::Key::X) && !i.modifiers.command {
                state.gizmo_space = match state.gizmo_space {
                    GizmoSpace::World => GizmoSpace::Local,
                    GizmoSpace::Local => GizmoSpace::World,
                };
            }
        });
    }
}
