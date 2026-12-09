//! 툴바: 파일 메뉴, 되돌리기·다시, 기즈모, 보기 방식, Play 버튼, 문서 이름.

use engine_ecs::World;
use engine_ui::egui;

use super::{PanelCx, shortcuts};
use crate::EditorState;
use crate::actions::Action;
use crate::doc::{EditorDoc, History};
use crate::play::{PlaySession, PlayState};
use crate::viewport::{GizmoMode, ViewMode};

/// 툴바가 보여 주는 Undo·Redo 이름과 Play 상태.
pub(super) struct Status {
    undo: Option<String>,
    redo: Option<String>,
    play: PlayState,
    paused: bool,
}

impl Status {
    /// 월드의 `History`와 `PlaySession`에서 읽는다.
    pub(super) fn of(world: &World) -> Self {
        let (undo, redo) = world.resource::<History>().map_or_default(|h| {
            let (u, r) = h.labels();
            (
                u.last().map(|s| (*s).to_owned()),
                r.last().map(|s| (*s).to_owned()),
            )
        });
        let (play, paused) = world
            .resource::<PlaySession>()
            .map_or((PlayState::Stopped, false), |p| (p.state, p.paused));
        Self {
            undo,
            redo,
            play,
            paused,
        }
    }
}

/// 툴바를 그리고 도구 단축키를 처리한다.
pub(super) fn show(ui: &mut egui::Ui, cx: &mut PanelCx<'_>, status: &Status) {
    egui::Panel::top("editor_toolbar").show(ui, |ui| {
        ui.horizontal(|ui| {
            file_menu(ui, cx.state, cx.actions);
            ui.separator();
            history_buttons(ui, status, cx.actions);
            ui.separator();
            gizmo_buttons(ui, cx.state);
            ui.separator();
            view_buttons(ui, cx.camera.mode, cx.actions);
            ui.separator();
            play_buttons(ui, status, cx.actions);
            ui.separator();
            title(ui, cx.doc);
        });
    });
    shortcuts::tools(ui.ctx(), cx.state);
}

/// 파일 메뉴: 새 씬, 열기(최근·목록), 저장.
fn file_menu(ui: &mut egui::Ui, state: &EditorState, actions: &mut Vec<Action>) {
    ui.menu_button("파일", |ui| {
        if ui.button("새 씬").clicked() {
            actions.push(Action::New);
            ui.close();
        }
        ui.menu_button("열기", |ui| {
            if !state.recent.is_empty() {
                ui.weak("최근");
                for path in &state.recent {
                    if ui.button(path).clicked() {
                        actions.push(Action::Open(path.into()));
                        ui.close();
                    }
                }
                ui.separator();
            }
            for scene in &state.scenes {
                if ui.button(scene).clicked() {
                    actions.push(Action::Open(scene.into()));
                    ui.close();
                }
            }
        });
        if ui.button("저장 (Ctrl+S)").clicked() {
            actions.push(Action::Save(None));
            ui.close();
        }
    });
}

/// 되돌리기·다시 버튼.
fn history_buttons(ui: &mut egui::Ui, status: &Status, actions: &mut Vec<Action>) {
    let (undo, redo) = (status.undo.as_deref(), status.redo.as_deref());
    if ui
        .add_enabled(undo.is_some(), egui::Button::new("되돌리기"))
        .on_hover_text(format!("되돌리기 (Ctrl+Z): {}", undo.unwrap_or("")))
        .clicked()
    {
        actions.push(Action::Undo);
    }
    if ui
        .add_enabled(redo.is_some(), egui::Button::new("다시"))
        .on_hover_text(format!("다시 하기 (Ctrl+Y): {}", redo.unwrap_or("")))
        .clicked()
    {
        actions.push(Action::Redo);
    }
}

/// 기즈모 종류 고르기.
fn gizmo_buttons(ui: &mut egui::Ui, state: &mut EditorState) {
    for (mode, label, key) in [
        (GizmoMode::Move, "이동", "W"),
        (GizmoMode::Rotate, "회전", "E"),
        (GizmoMode::Scale, "크기", "R"),
    ] {
        ui.selectable_value(&mut state.gizmo, mode, label)
            .on_hover_text(key);
    }
}

/// 보기 방식(2D·3D) 고르기.
fn view_buttons(ui: &mut egui::Ui, current: ViewMode, actions: &mut Vec<Action>) {
    let mut mode = current;
    ui.selectable_value(&mut mode, ViewMode::TwoD, "2D");
    ui.selectable_value(&mut mode, ViewMode::ThreeD, "3D");
    if mode != current {
        actions.push(Action::SetMode(mode));
    }
}

/// Play 상태에 맞는 실행·멈춤·한 프레임·정지 버튼.
fn play_buttons(ui: &mut egui::Ui, status: &Status, actions: &mut Vec<Action>) {
    let paused = status.paused;
    match status.play {
        PlayState::Stopped => {
            if ui.button("▶ Play").clicked() {
                actions.push(Action::Play);
            }
        }
        PlayState::Starting => {
            ui.spinner();
            ui.label("빌드 중");
            if ui.button("■ Stop").clicked() {
                actions.push(Action::Stop);
            }
        }
        PlayState::Running => {
            if ui.button(if paused { "계속" } else { "멈춤" }).clicked() {
                actions.push(Action::TogglePause);
            }
            if ui.button("한 프레임").clicked() {
                actions.push(Action::Step);
            }
            if ui.button("■ Stop").clicked() {
                actions.push(Action::Stop);
            }
        }
    }
}

/// 문서 경로와 바뀜 표시.
fn title(ui: &mut egui::Ui, doc: &EditorDoc) {
    let title = doc
        .path
        .as_ref()
        .map_or_else(|| "(새 씬)".to_owned(), |p| p.display().to_string());
    ui.label(format!("{title}{}", if doc.dirty() { " *" } else { "" }));
}
