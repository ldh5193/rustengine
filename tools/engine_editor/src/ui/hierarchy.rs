//! 계층 패널: 엔티티 트리, 끌어서 부모 바꾸기, 오른쪽 클릭 메뉴.

use engine_scene::prefab::PrefabUse;
use engine_ui::egui;
use glam::DVec3;

use super::PanelCx;
use crate::actions::{Action, display_name};
use crate::doc::EditOp;
use crate::viewport::{EditorCamera, ViewMode};

/// 끌고 다니는 엔티티 키.
#[derive(Debug, Clone)]
struct EntityDrag(String);

/// 트리 행 하나가 보여 주는 엔티티.
struct Row<'a> {
    key: &'a str,
    name: String,
    selected: bool,
    instance: Option<&'a PrefabUse>,
    part: bool,
}

/// 계층 패널을 그린다.
pub(super) fn show(ui: &mut egui::Ui, cx: &mut PanelCx<'_>) {
    header(ui, cx.camera, cx.actions);
    ui.separator();
    egui::ScrollArea::vertical().show(ui, |ui| {
        let doc = cx.doc;
        let roots: Vec<String> = doc
            .shown()
            .entities
            .iter()
            .filter(|e| e.parent.as_ref().is_none_or(|p| doc.entity(p).is_none()))
            .map(|e| e.key.clone())
            .collect();
        for key in roots {
            tree_row(ui, cx, &key, 0);
        }
        root_drop_area(ui, cx.actions);
    });
}

/// 제목과 엔티티 만들기 버튼.
fn header(ui: &mut egui::Ui, camera: &EditorCamera, actions: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        ui.heading("계층");
        if ui.button("+ 엔티티").clicked() {
            let at = match camera.mode {
                ViewMode::TwoD => DVec3::new(camera.center.x, camera.center.y, 0.0),
                ViewMode::ThreeD => camera.target,
            };
            actions.push(Action::CreateEntity { parent: None, at });
        }
    });
}

/// 트리 아래 빈 곳: 놓으면 최상위로, 클릭하면 선택 해제.
fn root_drop_area(ui: &mut egui::Ui, actions: &mut Vec<Action>) {
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), 40.0_f32.max(ui.available_height())),
        egui::Sense::click(),
    );
    if let Some(dragged) = response.dnd_release_payload::<EntityDrag>() {
        actions.push(Action::Edit {
            label: format!("`{}` 최상위로", dragged.0),
            op: EditOp::SetParent {
                key: dragged.0.clone(),
                parent: None,
            },
            gesture: None,
        });
    }
    if response.dnd_hover_payload::<EntityDrag>().is_some() {
        ui.painter().rect_stroke(
            rect,
            2.0,
            egui::Stroke::new(1.0, egui::Color32::GRAY),
            egui::StrokeKind::Inside,
        );
    }
    if response.clicked() {
        actions.push(Action::Select(None));
    }
}

/// 엔티티 행과 그 자손 행들을 그린다.
fn tree_row(ui: &mut egui::Ui, cx: &mut PanelCx<'_>, key: &str, depth: usize) {
    if depth > 64 {
        return;
    }
    let doc = cx.doc;
    let Some(entity) = doc.entity(key) else {
        return;
    };
    let row = Row {
        key,
        name: display_name(entity),
        selected: cx.state.is_selected(key),
        instance: doc.raw_entity(key).and_then(|e| e.prefab.as_ref()),
        part: doc.is_part(key),
    };
    let shown = row_widgets(ui, &row, depth);
    let label = shown.inner;
    select_on_click(ui, &label, key, cx.actions);
    drop_on_row(ui, &shown.response, key, cx.actions);
    label.context_menu(|ui| {
        entity_menu(ui, key, cx.actions);
        ui.separator();
        prefab_menu(ui, &row, cx.actions);
    });
    for child in doc.children(key) {
        tree_row(ui, cx, &child, depth + 1);
    }
}

/// 행의 이름 글자 (프리팹 인스턴스·프리팹 안 엔티티는 색으로 구분).
fn row_text(row: &Row<'_>) -> egui::RichText {
    let (name, instance, part) = (&row.name, row.instance, row.part);
    if instance.is_some() {
        egui::RichText::new(name).color(egui::Color32::from_rgb(110, 170, 255))
    } else if part {
        egui::RichText::new(name)
            .italics()
            .color(egui::Color32::from_rgb(140, 160, 190))
    } else {
        egui::RichText::new(name)
    }
}

/// 들여쓴 이름표(끌 수 있음)와 키·프리팹 표시를 그리고 이름표 응답을 돌려준다.
fn row_widgets(
    ui: &mut egui::Ui,
    row: &Row<'_>,
    depth: usize,
) -> egui::InnerResponse<egui::Response> {
    let (key, name, selected) = (row.key, &row.name, row.selected);
    let (instance, part) = (row.instance, row.part);
    let text = row_text(row);
    ui.horizontal(|ui| {
        #[expect(clippy::cast_precision_loss, reason = "들여쓰기")]
        ui.add_space(depth as f32 * 14.0);
        let label = if part {
            ui.selectable_label(selected, text)
        } else {
            ui.dnd_drag_source(
                ui.scope_id().with(("entity", key)),
                EntityDrag(key.to_owned()),
                |ui| ui.selectable_label(selected, text),
            )
            .inner
        };
        if name != key {
            ui.weak(key);
        }
        if let Some(prefab) = instance {
            let file = prefab.source.path.rsplit('/').next().unwrap_or_default();
            ui.weak(format!("[프리팹 {file}]"));
        }
        label
    })
}

/// 클릭으로 선택 (Ctrl = 넣고 빼기, Shift = 범위).
fn select_on_click(ui: &egui::Ui, label: &egui::Response, key: &str, actions: &mut Vec<Action>) {
    if label.clicked() {
        let modifiers = ui.ctx().input(|i| i.modifiers);
        actions.push(if modifiers.command {
            Action::ToggleSelect(key.to_owned())
        } else if modifiers.shift {
            Action::SelectRange(key.to_owned())
        } else {
            Action::Select(Some(key.to_owned()))
        });
    }
}

/// 다른 엔티티를 이 행에 놓으면 자식으로 만든다.
fn drop_on_row(ui: &egui::Ui, response: &egui::Response, key: &str, actions: &mut Vec<Action>) {
    if let Some(dragged) = response.dnd_release_payload::<EntityDrag>()
        && dragged.0 != key
    {
        actions.push(Action::Edit {
            label: format!("`{}` → `{key}` 아래로", dragged.0),
            op: EditOp::SetParent {
                key: dragged.0.clone(),
                parent: Some(key.to_owned()),
            },
            gesture: None,
        });
    }
    if response.dnd_hover_payload::<EntityDrag>().is_some() {
        ui.painter().rect_stroke(
            response.rect,
            2.0,
            egui::Stroke::new(1.5, egui::Color32::from_rgb(255, 200, 60)),
            egui::StrokeKind::Inside,
        );
    }
}

/// 오른쪽 클릭 메뉴: 자식 만들기·복제·지우기.
fn entity_menu(ui: &mut egui::Ui, key: &str, actions: &mut Vec<Action>) {
    if ui.button("자식 만들기").clicked() {
        actions.push(Action::CreateEntity {
            parent: Some(key.to_owned()),
            at: DVec3::ZERO,
        });
        ui.close();
    }
    if ui.button("복제 (Ctrl+D)").clicked() {
        actions.push(Action::Select(Some(key.to_owned())));
        actions.push(Action::DuplicateSelected);
        ui.close();
    }
    if ui.button("지우기 (Delete)").clicked() {
        actions.push(Action::Select(Some(key.to_owned())));
        actions.push(Action::DeleteSelected);
        ui.close();
    }
}

/// 오른쪽 클릭 메뉴: 프리팹 열기·풀기·만들기와 덮어쓰기 적용·되돌리기.
fn prefab_menu(ui: &mut egui::Ui, row: &Row<'_>, actions: &mut Vec<Action>) {
    let (key, instance, part) = (row.key, row.instance, row.part);
    if let Some(prefab) = instance {
        if ui.button("프리팹 열기").clicked() {
            actions.push(Action::Open(prefab.source.path.clone().into()));
            ui.close();
        }
        if ui.button("프리팹 풀기 (보통 엔티티로)").clicked() {
            actions.push(Action::UnpackPrefab {
                key: key.to_owned(),
            });
            ui.close();
        }
    } else if !part && ui.button("프리팹으로 만들기").clicked() {
        actions.push(Action::MakePrefab {
            key: key.to_owned(),
            path: None,
        });
        ui.close();
    }
    if (instance.is_some() || part) && ui.button("덮어쓰기 모두 프리팹에 적용").clicked()
    {
        actions.push(Action::ApplyOverride {
            key: key.to_owned(),
            component: None,
        });
        ui.close();
    }
    if (instance.is_some() || part) && ui.button("덮어쓰기 모두 되돌리기").clicked() {
        actions.push(Action::RevertOverride {
            key: key.to_owned(),
            component: None,
        });
        ui.close();
    }
}
