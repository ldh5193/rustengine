//! 아래 패널의 문제 탭과 실행 중 탭.

use engine_ecs::World;
use engine_ui::egui;
use serde_json::{Value as Json, json};

use crate::actions::Action;
use crate::live::LiveView;
use crate::play::{PlaySession, PlayState};
use crate::problems::Problems;

/// 문제 목록: 줄을 누르면 그 엔티티를 고르고 카메라를 맞춘다.
pub(super) fn problems_tab(ui: &mut egui::Ui, world: &World, actions: &mut Vec<Action>) {
    let Some(problems) = world.resource::<Problems>() else {
        return;
    };
    if problems.list.is_empty() {
        ui.weak("문제가 없습니다");
        return;
    }
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for problem in &problems.list {
                let place = problem.key.as_deref().unwrap_or("(씬)");
                let text = format!("{place}  {}  —  {}", problem.at, problem.message);
                match &problem.key {
                    Some(key) => {
                        if ui.link(text).clicked() {
                            actions.push(Action::Select(Some(key.clone())));
                            actions.push(Action::FrameSelected);
                        }
                    }
                    None => {
                        ui.label(text);
                    }
                }
            }
        });
}

/// 실행 중 탭: 게임의 엔티티 목록과 고른 엔티티의 값 (고치면 게임에 바로 반영).
pub(super) fn live_tab(ui: &mut egui::Ui, world: &mut World, actions: &mut Vec<Action>) {
    let running = world
        .resource::<PlaySession>()
        .is_some_and(|p| p.state == PlayState::Running);
    let Some(live) = world.resource_mut::<LiveView>() else {
        return;
    };
    if !running {
        ui.weak(
            "Play 중일 때 게임의 엔티티와 값을 여기서 보고 고칩니다 (씬 파일은 바뀌지 않습니다)",
        );
        return;
    }
    if let Some(error) = &live.error {
        ui.colored_label(egui::Color32::from_rgb(255, 120, 90), error);
    }
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.set_width(260.0);
            ui.add(
                egui::TextEdit::singleline(&mut live.filter)
                    .hint_text("검색")
                    .desired_width(240.0),
            );
            ui.weak(format!("엔티티 {}개", live.count));
            entity_list(ui, live, actions);
        });
        ui.separator();
        ui.vertical(|ui| detail(ui, live, actions));
    });
}

/// 게임 엔티티 목록.
fn entity_list(ui: &mut egui::Ui, live: &LiveView, actions: &mut Vec<Action>) {
    let filter = live.filter.to_lowercase();
    egui::ScrollArea::vertical()
        .id_salt("editor_live_list")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for entity in &live.entities {
                if !filter.is_empty() && !entity.label().to_lowercase().contains(&filter) {
                    continue;
                }
                let selected = live.selected.as_deref() == Some(entity.id.as_str());
                let label = format!("{}  [{}]", entity.label(), entity.id);
                if ui.selectable_label(selected, label).clicked() {
                    actions.push(Action::LiveSelect(Some(entity.id.clone())));
                }
            }
        });
}

/// 고른 엔티티의 컴포넌트 값.
fn detail(ui: &mut egui::Ui, live: &mut LiveView, actions: &mut Vec<Action>) {
    egui::ScrollArea::vertical()
        .id_salt("editor_live_detail")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let (Some(id), Some(Json::Object(components))) = (&live.selected, &mut live.detail)
            else {
                ui.weak("왼쪽에서 엔티티를 고르세요");
                return;
            };
            for (name, value) in components.iter_mut() {
                egui::CollapsingHeader::new(name.as_str())
                    .id_salt(("editor_live", name.as_str()))
                    .show(ui, |ui| {
                        if let Some((path, value)) = field(ui, "", value) {
                            actions.push(Action::LiveSet {
                                entity: id.clone(),
                                component: name.clone(),
                                path,
                                value,
                            });
                        }
                    });
            }
        });
}

/// 값 하나를 그리고, 고쳤으면 (필드 경로, 새 값)을 돌려준다.
fn field(ui: &mut egui::Ui, path: &str, value: &mut Json) -> Option<(String, Json)> {
    let join = |name: &str| {
        if path.is_empty() {
            name.to_owned()
        } else {
            format!("{path}.{name}")
        }
    };
    match value {
        Json::Bool(flag) => ui
            .checkbox(flag, "")
            .changed()
            .then(|| (path.to_owned(), json!(*flag))),
        Json::Number(number) => {
            let whole = number.is_i64() || number.is_u64();
            let mut edited = number.as_f64().unwrap_or(0.0);
            let speed = if whole { 1.0 } else { 0.05 };
            if !ui
                .add(egui::DragValue::new(&mut edited).speed(speed))
                .changed()
            {
                return None;
            }
            #[expect(clippy::cast_possible_truncation, reason = "정수 필드에 넣을 값")]
            let new = if whole {
                json!(edited.round() as i64)
            } else {
                json!(edited)
            };
            *value = new.clone();
            Some((path.to_owned(), new))
        }
        Json::String(text) => ui
            .add(egui::TextEdit::singleline(text).desired_width(200.0))
            .changed()
            .then(|| (path.to_owned(), json!(text.clone()))),
        Json::Array(items) => {
            let mut changed = None;
            for (i, item) in items.iter_mut().enumerate() {
                changed = changed.or(row(ui, &i.to_string(), &join(&i.to_string()), item));
            }
            changed
        }
        Json::Object(fields) => {
            let mut changed = None;
            for (name, item) in fields.iter_mut() {
                changed = changed.or(row(ui, name, &join(name), item));
            }
            changed
        }
        Json::Null => {
            ui.weak("없음");
            None
        }
    }
}

/// 이름표와 값 한 줄 (묶음 값은 들여 쓴다).
fn row(ui: &mut egui::Ui, name: &str, path: &str, value: &mut Json) -> Option<(String, Json)> {
    if value.is_object() || value.is_array() {
        ui.label(name);
        ui.indent(("editor_live_field", path), |ui| field(ui, path, value))
            .inner
    } else {
        ui.horizontal(|ui| {
            ui.label(name);
            field(ui, path, value)
        })
        .inner
    }
}
