//! 툴바: 파일 메뉴, 되돌리기·다시, 기즈모, 보기 방식, Play 버튼, 문서 이름.

use engine_ecs::World;
use engine_ui::egui;

use super::{PanelCx, shortcuts};
use crate::actions::Action;
use crate::doc::{EditorDoc, History};
use crate::play::{PlaySession, PlayState};
use crate::viewport::{GizmoMode, GizmoSpace, HelperMode, ViewMode};
use crate::{Dialog, EditorState};

/// 툴바가 보여 주는 Undo·Redo 이름과 Play 상태.
pub(super) struct Status {
    undo: Option<String>,
    redo: Option<String>,
    play: PlayState,
    paused: bool,
    reloading: bool,
    project: Option<std::path::PathBuf>,
    /// 배포 묶음을 만드는 중인지 (게임이 없으면 `None`).
    packaging: Option<bool>,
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
        let (play, paused, reloading) = world
            .resource::<PlaySession>()
            .map_or((PlayState::Stopped, false, false), |p| {
                (p.state, p.paused, p.reloading)
            });
        Self {
            undo,
            redo,
            play,
            paused,
            reloading,
            project: world
                .resource::<crate::project::Project>()
                .map(|p| p.root.clone()),
            packaging: world
                .resource::<crate::project::Project>()
                .is_some_and(|p| p.game.is_some())
                .then(|| {
                    world
                        .resource::<crate::packaging::Packaging>()
                        .is_some_and(|p| p.running)
                }),
        }
    }
}

/// 툴바를 그리고 도구 단축키를 처리한다.
pub(super) fn show(ui: &mut egui::Ui, cx: &mut PanelCx<'_>, status: &Status) {
    egui::Panel::top("editor_toolbar").show(ui, |ui| {
        ui.horizontal(|ui| {
            file_menu(ui, cx.doc, cx.state, status, cx.actions);
            ui.separator();
            history_buttons(ui, status, cx.actions);
            ui.separator();
            gizmo_buttons(ui, cx.state);
            snap_menu(ui, cx.state, cx.actions);
            ui.separator();
            view_buttons(ui, cx.camera.mode, cx.actions);
            helper_menu(ui, cx.state.helpers, cx.actions);
            ui.separator();
            play_buttons(ui, status, cx.actions);
            ui.separator();
            title(ui, cx.doc);
            if status.packaging == Some(true) {
                ui.spinner();
                ui.label("배포 묶음 만드는 중");
            }
        });
    });
    shortcuts::tools(ui.ctx(), cx.state);
}

/// 파일 메뉴: 새 씬, 열기(최근·목록), 저장, 외부 편집기, 설정, 끝내기.
fn file_menu(
    ui: &mut egui::Ui,
    doc: &EditorDoc,
    state: &mut EditorState,
    status: &Status,
    actions: &mut Vec<Action>,
) {
    let guarded = |action: Action| Action::Guarded(Box::new(action));
    ui.menu_button("파일", |ui| {
        if ui.button("새 씬 (Ctrl+N)").clicked() {
            actions.push(guarded(Action::New));
            ui.close();
        }
        ui.menu_button("열기", |ui| {
            if !state.recent.is_empty() {
                ui.weak("최근");
                for path in &state.recent {
                    if ui.button(path).clicked() {
                        actions.push(guarded(Action::Open(path.into())));
                        ui.close();
                    }
                }
                ui.separator();
            }
            for scene in &state.scenes {
                if ui.button(scene).clicked() {
                    actions.push(guarded(Action::Open(scene.into())));
                    ui.close();
                }
            }
        });
        if ui.button("저장 (Ctrl+S)").clicked() {
            actions.push(Action::Save(None));
            ui.close();
        }
        if ui.button("다른 이름으로 저장… (Ctrl+Shift+S)").clicked() {
            state.dialog = Some(Dialog::SaveAs(super::dialogs::save_as_default(doc)));
            ui.close();
        }
        ui.separator();
        if ui
            .add_enabled(
                status.project.is_some(),
                egui::Button::new("외부 편집기로 프로젝트 열기"),
            )
            .on_hover_text(&state.settings.external_editor)
            .clicked()
        {
            actions.push(Action::OpenExternal(None, 1));
            ui.close();
        }
        if ui.button("빠른 열기… (Ctrl+P)").clicked() {
            state.dialog = Some(Dialog::QuickOpen(String::new(), 0));
            ui.close();
        }
        ui.add_enabled_ui(status.packaging == Some(false), |ui| {
            ui.menu_button("배포 묶음 만들기", |ui| {
                for (label, hint, ship) in [
                    ("개발용", "콘솔 창이 뜨고 에셋은 폴더 그대로", false),
                    (
                        "출시용",
                        "콘솔 창 없음 + 에셋 묶음 파일 (--ship --pak)",
                        true,
                    ),
                ] {
                    if ui.button(label).on_hover_text(hint).clicked() {
                        actions.push(Action::Package { ship, debug: false });
                        ui.close();
                    }
                }
            });
        });
        if ui.button("환경 설정…").clicked() {
            state.dialog = Some(Dialog::Settings(state.settings.clone()));
            ui.close();
        }
        if ui.button("단축키 (F1)").clicked() {
            state.dialog = Some(Dialog::Shortcuts);
            ui.close();
        }
        ui.separator();
        if ui.button("끝내기").clicked() {
            actions.push(guarded(Action::Quit));
            ui.close();
        }
    });
}

/// 스냅 메뉴: 늘 스냅, 격자 표시, 이동·회전·크기 간격.
fn snap_menu(ui: &mut egui::Ui, state: &mut EditorState, actions: &mut Vec<Action>) {
    let mut snap = state.snap;
    ui.menu_button("스냅", |ui| {
        ui.checkbox(&mut snap.always, "늘 스냅 (끄면 Ctrl을 누를 때만)");
        ui.checkbox(&mut snap.grid, "격자 보기");
        egui::Grid::new("editor_snap")
            .num_columns(2)
            .show(ui, |ui| {
                ui.label("이동 2D (px)");
                ui.add(
                    egui::DragValue::new(&mut snap.move_2d)
                        .speed(0.5)
                        .range(0.01..=4096.0),
                );
                ui.end_row();
                ui.label("이동 3D (m)");
                ui.add(
                    egui::DragValue::new(&mut snap.move_3d)
                        .speed(0.01)
                        .range(0.001..=1000.0),
                );
                ui.end_row();
                ui.label("회전 (도)");
                ui.add(
                    egui::DragValue::new(&mut snap.angle)
                        .speed(0.5)
                        .range(0.1..=180.0),
                );
                ui.end_row();
                ui.label("크기");
                ui.add(
                    egui::DragValue::new(&mut snap.scale)
                        .speed(0.01)
                        .range(0.001..=10.0),
                );
                ui.end_row();
            });
    });
    if snap != state.snap {
        state.snap = snap;
        if ui.input(|i| i.pointer.any_down()) {
            state.layout_dirty = true;
        } else {
            actions.push(Action::SetSnap(snap));
        }
    }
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
    let local = state.gizmo_space == GizmoSpace::Local;
    if ui
        .button(if local { "로컬" } else { "월드" })
        .on_hover_text("기즈모 기준 축 (X): 월드 축 ↔ 엔티티가 돌아간 방향")
        .clicked()
    {
        state.gizmo_space = if local {
            GizmoSpace::World
        } else {
            GizmoSpace::Local
        };
    }
}

/// 모양 표시(콜라이더·빛·카메라) 범위 고르기.
fn helper_menu(ui: &mut egui::Ui, current: HelperMode, actions: &mut Vec<Action>) {
    let mut mode = current;
    ui.menu_button("모양", |ui| {
        ui.weak("콜라이더 · 빛 범위 · 카메라 영역");
        ui.radio_value(&mut mode, HelperMode::Selected, "선택한 것만");
        ui.radio_value(&mut mode, HelperMode::All, "모두");
        ui.radio_value(&mut mode, HelperMode::Off, "끄기");
    });
    if mode != current {
        actions.push(Action::SetHelpers(mode));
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
            if status.reloading {
                ui.spinner();
                ui.label("코드 반영 중");
            } else if ui
                .button("코드 반영")
                .on_hover_text("게임을 다시 빌드하고 월드를 유지한 채 새 코드로 재시작")
                .clicked()
            {
                actions.push(Action::Reload);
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
