//! 대화 상자: 다른 이름으로 저장, 저장 확인, 새 에셋, 에셋 옮기기·지우기, 설정, 단축키, 복구, 빠른 열기.

use engine_ui::egui;

use super::shortcuts;
use crate::actions::Action;
use crate::doc::EditorDoc;
use crate::{AssetKind, Dialog, EditorState, Settings, quick};

/// 다른 이름으로 저장의 처음 경로 (지금 문서 경로, 없으면 `scenes/new.scene.ron`).
pub(super) fn save_as_default(doc: &EditorDoc) -> String {
    doc.path.as_ref().map_or_else(
        || "scenes/new.scene.ron".to_owned(),
        |p| p.to_string_lossy().replace('\\', "/"),
    )
}

/// 대화 상자가 끝나는 방식.
enum Outcome {
    Keep,
    Close,
    Replace(Dialog),
    Run(Vec<Action>),
}

/// 떠 있는 대화 상자를 그리고 고른 동작을 쌓는다.
pub(super) fn show(
    ctx: &egui::Context,
    doc: &EditorDoc,
    state: &mut EditorState,
    actions: &mut Vec<Action>,
) {
    let Some(mut dialog) = state.dialog.take() else {
        return;
    };
    let mut outcome = Outcome::Keep;
    let modal = egui::Modal::new(egui::Id::unique("editor_dialog")).show(ctx, |ui| {
        ui.set_min_width(360.0);
        outcome = match &mut dialog {
            Dialog::SaveAs(path) => save_as(ui, path),
            Dialog::Unsaved(next) => unsaved(ui, doc, next),
            Dialog::NewAsset(kind, path) => new_asset(ui, *kind, path),
            Dialog::MoveAsset(from, to) => move_asset(ui, from, to),
            Dialog::DeleteAsset(path, refs) => delete_asset(ui, path, *refs),
            Dialog::Settings(draft) => settings(ui, draft),
            Dialog::Shortcuts => shortcut_list(ui),
            Dialog::Recover => recover(ui),
            Dialog::QuickOpen(query, index) => quick_open(ui, doc, &state.scenes, query, index),
        };
    });
    match outcome {
        Outcome::Keep if modal.should_close() => {}
        Outcome::Keep => state.dialog = Some(dialog),
        Outcome::Close => {}
        Outcome::Replace(next) => state.dialog = Some(next),
        Outcome::Run(run) => actions.extend(run),
    }
}

/// 경로 입력 칸 하나 (Enter = 확인).
fn path_field(ui: &mut egui::Ui, text: &mut String) -> bool {
    let response = ui.add(egui::TextEdit::singleline(text).desired_width(340.0));
    if !response.has_focus() && !response.lost_focus() {
        response.request_focus();
    }
    response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
}

/// 확인·취소 버튼 줄.
fn confirm_row(ui: &mut egui::Ui, confirm: &str) -> (bool, bool) {
    let mut result = (false, false);
    ui.horizontal(|ui| {
        result.0 = ui.button(confirm).clicked();
        result.1 = ui.button("취소").clicked();
    });
    result
}

fn save_as(ui: &mut egui::Ui, path: &mut String) -> Outcome {
    ui.heading("다른 이름으로 저장");
    ui.weak("에셋 폴더 기준 경로 (.scene.ron 또는 .prefab.ron)");
    let entered = path_field(ui, path);
    let (ok, cancel) = confirm_row(ui, "저장");
    if (ok || entered) && !path.trim().is_empty() {
        Outcome::Run(vec![Action::Save(Some(path.trim().into()))])
    } else if cancel {
        Outcome::Close
    } else {
        Outcome::Keep
    }
}

fn unsaved(ui: &mut egui::Ui, doc: &EditorDoc, next: &Action) -> Outcome {
    ui.heading("저장하지 않은 변경이 있습니다");
    ui.label("씬이나 코드 파일에 저장하지 않은 변경이 있습니다. 어떻게 할까요?");
    let mut outcome = Outcome::Keep;
    ui.horizontal(|ui| {
        if ui.button("저장하고 계속").clicked() {
            outcome = if doc.path.is_some() || !doc.dirty() {
                let mut run = vec![Action::SaveAllCode];
                if doc.dirty() {
                    run.push(Action::Save(None));
                }
                run.push(next.clone());
                Outcome::Run(run)
            } else {
                Outcome::Replace(Dialog::SaveAs(save_as_default(doc)))
            };
        }
        if ui.button("버리고 계속").clicked() {
            outcome = Outcome::Run(vec![Action::DiscardCode, next.clone()]);
        }
        if ui.button("취소").clicked() {
            outcome = Outcome::Close;
        }
    });
    outcome
}

fn new_asset(ui: &mut egui::Ui, kind: AssetKind, path: &mut String) -> Outcome {
    ui.heading(match kind {
        AssetKind::Scene => "새 씬",
        AssetKind::Script => "새 스크립트",
    });
    ui.weak("에셋 폴더 기준 경로 (확장자는 알아서 붙습니다)");
    let entered = path_field(ui, path);
    let (ok, cancel) = confirm_row(ui, "만들기");
    if (ok || entered) && !path.trim().is_empty() {
        Outcome::Run(vec![Action::CreateAsset(kind, path.trim().to_owned())])
    } else if cancel {
        Outcome::Close
    } else {
        Outcome::Keep
    }
}

fn move_asset(ui: &mut egui::Ui, from: &str, to: &mut String) -> Outcome {
    ui.heading("에셋 옮기기 · 이름 바꾸기");
    ui.weak(format!("{from} → (씬·프리팹의 참조 경로도 함께 고칩니다)"));
    let entered = path_field(ui, to);
    let (ok, cancel) = confirm_row(ui, "옮기기");
    if (ok || entered) && !to.trim().is_empty() {
        Outcome::Run(vec![Action::MoveAsset {
            from: from.to_owned(),
            to: to.trim().to_owned(),
        }])
    } else if cancel {
        Outcome::Close
    } else {
        Outcome::Keep
    }
}

fn delete_asset(ui: &mut egui::Ui, path: &str, refs: usize) -> Outcome {
    ui.heading("에셋 지우기");
    ui.label(format!("`{path}`와 .meta를 지웁니다. 되돌릴 수 없습니다."));
    if refs > 0 {
        ui.colored_label(
            egui::Color32::from_rgb(255, 140, 90),
            format!("씬·프리팹 {refs}곳에서 이 에셋을 쓰고 있습니다 (지우면 깨집니다)"),
        );
    }
    let (ok, cancel) = confirm_row(ui, "지우기");
    if ok {
        Outcome::Run(vec![Action::DeleteAsset(path.to_owned())])
    } else if cancel {
        Outcome::Close
    } else {
        Outcome::Keep
    }
}

fn settings(ui: &mut egui::Ui, edited: &mut Settings) -> Outcome {
    ui.heading("환경 설정");
    ui.horizontal(|ui| {
        ui.label("외부 편집기");
        ui.add(egui::TextEdit::singleline(&mut edited.external_editor).desired_width(240.0))
            .on_hover_text("{file}·{line} 자리에 파일과 줄 번호가 들어갑니다");
    });
    ui.horizontal(|ui| {
        ui.label("UI 배율");
        ui.add(
            egui::DragValue::new(&mut edited.ui_scale)
                .speed(0.01)
                .range(0.5..=3.0),
        );
        if ui.small_button("기본값").clicked() {
            *edited = Settings::default();
        }
    });
    ui.horizontal(|ui| {
        ui.label("자동 저장 간격 (초, 0 = 끔)");
        ui.add(
            egui::DragValue::new(&mut edited.autosave_secs)
                .speed(1.0)
                .range(0.0..=3600.0),
        );
    });
    let (ok, cancel) = confirm_row(ui, "적용");
    if ok {
        Outcome::Run(vec![Action::SetSettings(edited.clone())])
    } else if cancel {
        Outcome::Close
    } else {
        Outcome::Keep
    }
}

fn shortcut_list(ui: &mut egui::Ui) -> Outcome {
    ui.heading("단축키");
    egui::Grid::new("editor_shortcuts")
        .num_columns(2)
        .striped(true)
        .show(ui, |ui| {
            for (keys, what) in shortcuts::HELP {
                ui.monospace(*keys);
                ui.label(*what);
                ui.end_row();
            }
        });
    if ui.button("닫기").clicked() {
        Outcome::Close
    } else {
        Outcome::Keep
    }
}

fn recover(ui: &mut egui::Ui) -> Outcome {
    ui.heading("저장되지 않은 작업이 남아 있습니다");
    ui.label("지난번에 저장하지 못한 이 씬의 자동 저장 사본이 있습니다. 복구할까요?");
    let mut outcome = Outcome::Keep;
    ui.horizontal(|ui| {
        if ui.button("복구").clicked() {
            outcome = Outcome::Run(vec![Action::Recover(true)]);
        }
        if ui.button("버리기").clicked() {
            outcome = Outcome::Run(vec![Action::Recover(false)]);
        }
        if ui.button("나중에").clicked() {
            outcome = Outcome::Close;
        }
    });
    outcome
}

fn quick_open(
    ui: &mut egui::Ui,
    doc: &EditorDoc,
    scenes: &[String],
    query: &mut String,
    index: &mut usize,
) -> Outcome {
    ui.heading("빠른 열기");
    ui.weak("엔티티 · 에셋 · 동작 이름의 일부 (↑↓로 고르고 Enter)");
    let before = query.clone();
    let entered = path_field(ui, query);
    if *query != before {
        *index = 0;
    }
    let assets = ui
        .ctx()
        .data(|d| d.get_temp::<super::AssetList>(egui::Id::unique("editor_asset_list")))
        .unwrap_or_default();
    let paths = quick::files(assets.0.iter().map(|(path, _, _)| path.as_str()), scenes);
    let found = quick::search(doc, &paths, query);
    let (down, up) = ui.input(|i| {
        (
            i.key_pressed(egui::Key::ArrowDown),
            i.key_pressed(egui::Key::ArrowUp),
        )
    });
    if down {
        *index += 1;
    }
    if up {
        *index = index.saturating_sub(1);
    }
    *index = (*index).min(found.len().saturating_sub(1));
    let mut picked = None;
    egui::ScrollArea::vertical()
        .max_height(320.0)
        .show(ui, |ui| {
            for (i, item) in found.iter().enumerate() {
                let row = ui.selectable_label(
                    i == *index,
                    format!("[{}] {}", item.kind.label(), item.label),
                );
                if (down || up) && i == *index {
                    row.scroll_to_me(None);
                }
                if row.clicked() {
                    picked = Some(i);
                }
            }
        });
    if entered {
        picked = Some(*index);
    }
    match picked.and_then(|i| found.get(i)) {
        Some(item) => Outcome::Run(quick::open(item)),
        None => Outcome::Keep,
    }
}
