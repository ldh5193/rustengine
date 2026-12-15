//! 인스펙터 패널: 선택한 엔티티의 프리팹 정보, 컴포넌트 편집, 컴포넌트 추가.

use engine_reflect::Value;
use engine_scene::SceneEntityDoc;
use engine_ui::egui;

use super::{PanelCx, brushes};
use crate::actions::Action;
use crate::doc::{EditOp, EditorDoc};
use crate::inspector;

/// 인스펙터가 그리는 컴포넌트 하나.
struct Section<'a> {
    key: &'a str,
    name: &'a str,
    stored: &'a Value,
    multi: bool,
}

/// 인스펙터 패널을 그린다.
pub(super) fn show(ui: &mut egui::Ui, cx: &mut PanelCx<'_>) {
    let (doc, schema) = (cx.doc, cx.schema);
    ui.heading("인스펙터");
    ui.weak(format!("스키마: {}", schema.source));
    ui.separator();
    let Some(key) = cx.state.selected.clone() else {
        ui.label("엔티티를 고르세요 (계층 또는 뷰포트 클릭)");
        return;
    };
    let Some(entity) = doc.entity(&key).cloned() else {
        return;
    };
    let multi = !cx.state.extra.is_empty();
    if multi {
        ui.colored_label(
            egui::Color32::from_rgb(110, 170, 255),
            format!(
                "{}개 선택 — 여기서 바꾼 필드는 같은 컴포넌트가 있는 선택 모두에 적용",
                cx.state.extra.len() + 1
            ),
        );
    }
    ui.horizontal(|ui| {
        ui.label("키");
        ui.monospace(&entity.key);
        if let Some(p) = &entity.parent {
            ui.weak(format!("부모 {p}"));
        }
    });
    prefab_info(ui, doc, &key, cx.actions);
    if let Some(stored) = doc.component(&key, "Tilemap") {
        brushes::tile_palette(ui, schema, stored, cx.state);
    }
    egui::ScrollArea::vertical().show(ui, |ui| {
        for (name, stored) in &entity.components {
            let section = Section {
                key: &key,
                name,
                stored,
                multi,
            };
            component_section(ui, cx, &section);
        }
        ui.separator();
        add_component_menu(ui, cx, &key, &entity);
    });
}

/// 프리팹에서 온 엔티티의 출처와 뺀 컴포넌트 되살리기.
fn prefab_info(ui: &mut egui::Ui, doc: &EditorDoc, key: &str, actions: &mut Vec<Action>) {
    let Some(link) = doc.link(key) else {
        return;
    };
    let source = doc
        .raw_entity(&link.instance)
        .and_then(|e| e.prefab.as_ref())
        .map_or_default(|p| p.source.path.clone());
    ui.horizontal_wrapped(|ui| {
        ui.colored_label(
            egui::Color32::from_rgb(110, 170, 255),
            format!("프리팹 {source}"),
        );
        if !link.local.is_empty() {
            ui.weak(format!(
                "안의 `{}` (인스턴스 {})",
                link.local, link.instance
            ));
        }
    });
    ui.weak("굵은 노란 이름 = 이 배치에서 덮어쓴 컴포넌트 (오른쪽 클릭 → 프리팹 값으로 / 프리팹에 적용)");
    let removed = doc.removed_components(key);
    if !removed.is_empty() {
        ui.horizontal_wrapped(|ui| {
            ui.weak("뺀 컴포넌트:");
            for name in removed {
                if ui.small_button(format!("{name} 되살리기")).clicked() {
                    actions.push(Action::RevertOverride {
                        key: key.to_owned(),
                        component: Some(name),
                    });
                }
            }
        });
    }
}

/// 컴포넌트 하나: 접는 머리말, 편집 위젯, 오른쪽 클릭 메뉴, 설명.
fn component_section(ui: &mut egui::Ui, cx: &mut PanelCx<'_>, section: &Section<'_>) {
    let (doc, schema) = (cx.doc, cx.schema);
    let (key, name) = (section.key, section.name);
    let id = format!("{key}/{name}");
    let overridden = doc.is_overridden(key, name);
    let title = if overridden {
        egui::RichText::new(format!("{name} *"))
            .strong()
            .color(egui::Color32::from_rgb(255, 200, 80))
    } else {
        egui::RichText::new(name).strong()
    };
    let header = egui::CollapsingHeader::new(title)
        .id_salt(&id)
        .default_open(true)
        .show(ui, |ui| component_body(ui, cx, section, &id));
    header
        .header_response
        .context_menu(|ui| component_menu(ui, section, overridden, cx.actions));
    if let Some(t) = schema
        .component_type(name)
        .and_then(|t| schema.type_schema(t))
        && !t.docs.is_empty()
    {
        header.header_response.on_hover_text(&t.docs);
    }
}

/// 컴포넌트 값을 스키마 위젯으로 그리고 바뀌면 편집 동작을 쌓는다.
fn component_body(ui: &mut egui::Ui, cx: &mut PanelCx<'_>, section: &Section<'_>, id: &str) {
    let (schema, actions) = (cx.schema, &mut *cx.actions);
    let (key, name, stored, multi) = (section.key, section.name, section.stored, section.multi);
    let Some(type_key) = schema.component_type(name).map(str::to_owned) else {
        ui.colored_label(
            egui::Color32::from_rgb(230, 160, 60),
            "스키마에 없는 컴포넌트 (게임을 --export-schema로 다시 실행)",
        );
        ui.monospace(engine_reflect::ron::to_string(stored));
        return;
    };
    let mut full = schema.filled(name, stored);
    if inspector::edit_value(ui, schema, &type_key, &mut full, id) {
        let label = format!("{key}.{name} 편집");
        let value = schema.stored(name, &full);
        actions.push(if multi {
            Action::EditAll {
                label,
                key: key.to_owned(),
                name: name.to_owned(),
                value,
                gesture: Some(id.to_owned()),
            }
        } else {
            Action::Edit {
                label,
                op: EditOp::SetComponent {
                    key: key.to_owned(),
                    name: name.to_owned(),
                    value: Some(value),
                },
                gesture: Some(id.to_owned()),
            }
        });
    }
}

/// 오른쪽 클릭 메뉴: 덮어쓰기 되돌리기·적용, 컴포넌트 빼기.
fn component_menu(
    ui: &mut egui::Ui,
    section: &Section<'_>,
    overridden: bool,
    actions: &mut Vec<Action>,
) {
    let (key, name) = (section.key, section.name);
    if overridden && ui.button("프리팹 값으로").clicked() {
        actions.push(Action::RevertOverride {
            key: key.to_owned(),
            component: Some(name.to_owned()),
        });
        ui.close();
    }
    if overridden && ui.button("프리팹에 적용").clicked() {
        actions.push(Action::ApplyOverride {
            key: key.to_owned(),
            component: Some(name.to_owned()),
        });
        ui.close();
    }
    if ui.button("복사").clicked() {
        actions.push(Action::CopyComponent {
            key: key.to_owned(),
            name: name.to_owned(),
        });
        ui.close();
    }
    if ui.button("기본값으로").clicked() {
        actions.push(Action::ResetComponent {
            key: key.to_owned(),
            name: name.to_owned(),
        });
        ui.close();
    }
    if ui.button("컴포넌트 빼기").clicked() {
        actions.push(Action::Edit {
            label: format!("{key}.{name} 빼기"),
            op: EditOp::SetComponent {
                key: key.to_owned(),
                name: name.to_owned(),
                value: None,
            },
            gesture: None,
        });
        ui.close();
    }
}

/// 아직 없는 컴포넌트를 검색해 붙이는 메뉴.
fn add_component_menu(ui: &mut egui::Ui, cx: &mut PanelCx<'_>, key: &str, entity: &SceneEntityDoc) {
    let (schema, state, actions) = (cx.schema, &mut *cx.state, &mut *cx.actions);
    if let Some((name, _)) = &state.component_clipboard
        && ui.button(format!("{name} 붙여넣기")).clicked()
    {
        actions.push(Action::PasteComponent {
            key: key.to_owned(),
        });
    }
    ui.menu_button("+ 컴포넌트", |ui| {
        ui.add(egui::TextEdit::singleline(&mut state.add_filter).hint_text("검색"));
        let filter = state.add_filter.to_lowercase();
        for name in schema.component_names() {
            if entity.components.iter().any(|(n, _)| n == name) {
                continue;
            }
            if !filter.is_empty() && !name.to_lowercase().contains(&filter) {
                continue;
            }
            if ui.button(name).clicked() {
                actions.push(Action::Edit {
                    label: format!("{key}.{name} 붙이기"),
                    op: EditOp::SetComponent {
                        key: key.to_owned(),
                        name: name.to_owned(),
                        value: Some(schema.new_component(name)),
                    },
                    gesture: None,
                });
                ui.close();
            }
        }
    });
}
