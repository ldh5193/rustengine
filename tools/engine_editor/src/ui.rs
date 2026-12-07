//! 에디터 화면: 툴바, 계층, 인스펙터, 에셋·로그, 뷰포트.

use engine_ecs::World;
use engine_reflect::Reflect;
use engine_transform::{GlobalTransform, Transform};
use engine_ui::{UiContext, egui};
use glam::DVec3;

use crate::actions::{Action, PendingActions, display_name};
use crate::assets_panel::{self, AssetPayload};
use crate::doc::{EditOp, EditorDoc, History};
use crate::play::{PlaySession, PlayState};
use crate::preview::Preview;
use crate::schema::EditorSchema;
use crate::viewport::{self, EditorCamera, GizmoDrag, GizmoMode, Projection, ViewMode};
use crate::{BottomTab, EditorState, inspector};

/// 에디터 UI (`Update`, 독점 시스템).
#[expect(clippy::too_many_lines, reason = "패널 배치와 리소스 꺼내기·돌려놓기")]
pub fn editor_ui(world: &mut World) {
    let Some(ctx) = world.resource::<UiContext>().cloned() else {
        return;
    };
    if !ctx.is_active() {
        return;
    }
    let ctx = ctx.0;
    let (Some(doc), Some(mut state), Some(mut camera)) = (
        world.remove_resource::<EditorDoc>(),
        world.remove_resource::<EditorState>(),
        world.remove_resource::<EditorCamera>(),
    ) else {
        return;
    };
    if !state.fonts_installed {
        install_fonts(&ctx);
        state.fonts_installed = true;
    }
    let schema = world
        .resource::<EditorSchema>()
        .cloned()
        .unwrap_or_default();
    let (undo_labels, redo_labels) = world.resource::<History>().map_or_default(|h| {
        let (u, r) = h.labels();
        (
            u.last().map(|s| (*s).to_owned()),
            r.last().map(|s| (*s).to_owned()),
        )
    });
    let play = world
        .resource::<PlaySession>()
        .map_or((PlayState::Stopped, false), |p| (p.state, p.paused));
    let mut actions = Vec::new();

    shortcuts(&ctx, &state, &mut actions);
    let screen = ctx.content_rect().size();
    let proj = Projection::new(&camera, screen);
    if let Some(s) = world.resource_mut::<EditorState>() {
        s.screen = (screen.x, screen.y);
    }

    let mut viewport_rect = None;
    ctx.root_ui(|ui| {
        toolbar(
            ui,
            &doc,
            &mut state,
            &camera,
            play,
            undo_labels.as_deref(),
            redo_labels.as_deref(),
            &mut actions,
        );
        let layout = state.layout;
        let force = std::mem::take(&mut state.force_layout);
        let sized = |panel: egui::Panel, size: f32| {
            if force {
                panel.exact_size(size)
            } else {
                panel.default_size(size)
            }
        };
        let left = sized(egui::Panel::left("editor_hierarchy"), layout.left)
            .resizable(true)
            .show(ui, |ui| {
                hierarchy(ui, &doc, &mut state, &camera, &mut actions);
            })
            .response
            .rect
            .width();
        let right = sized(egui::Panel::right("editor_inspector"), layout.right)
            .resizable(true)
            .show(ui, |ui| {
                inspector_panel(ui, &doc, &schema, &mut state, &mut actions);
            })
            .response
            .rect
            .width();
        let bottom_panel = sized(egui::Panel::bottom("editor_bottom"), layout.bottom);
        let bottom = bottom_panel
            .resizable(true)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut state.bottom_tab, BottomTab::Assets, "에셋");
                    ui.selectable_value(&mut state.bottom_tab, BottomTab::Log, "로그");
                });
                ui.separator();
                match state.bottom_tab {
                    BottomTab::Assets => assets_panel::show(ui, world, &mut state, &mut actions),
                    BottomTab::Log => {
                        egui::ScrollArea::vertical()
                            .stick_to_bottom(true)
                            .show(ui, |ui| {
                                for line in &state.log {
                                    ui.monospace(line);
                                }
                            });
                    }
                }
            })
            .response
            .rect
            .height();
        let now = crate::PanelLayout {
            left,
            right,
            bottom,
        };
        let moved = |a: f32, b: f32| (a - b).abs() > 0.5;
        if !force
            && (moved(now.left, layout.left)
                || moved(now.right, layout.right)
                || moved(now.bottom, layout.bottom))
        {
            state.layout = now;
            state.layout_dirty = true;
        }
        egui::CentralPanel::no_frame().show(ui, |ui| {
            viewport_rect = Some(ui.max_rect());
            viewport_panel(
                ui,
                world,
                &doc,
                &schema,
                &mut state,
                &mut camera,
                &proj,
                &mut actions,
            );
        });
    });

    if let (Some(rect), Some(settings)) = (
        viewport_rect,
        world.resource_mut::<engine::widgets::UiSettings>(),
    ) {
        let ppp = ctx.pixels_per_point();
        settings.area = Some(engine::widgets::Rect::new(
            glam::Vec2::new(rect.min.x, rect.min.y) * ppp,
            glam::Vec2::new(rect.width(), rect.height()) * ppp,
        ));
        settings.interactive = false;
        settings.design = true;
    }

    let pointer_down = ctx.input(|i| i.pointer.any_down());
    let save_layout = state.layout_dirty && !pointer_down;

    let busy = ctx.egui_is_using_pointer() || ctx.memory(|m| m.focused().is_some());
    if !busy {
        actions.push(Action::EndGesture);
    }

    world.insert_resource(doc);
    world.insert_resource(state);
    world.insert_resource(camera);
    if let Some(pending) = world.resource_mut::<PendingActions>() {
        pending.0.extend(actions);
    }
    if save_layout {
        crate::project::write_settings(world);
    }
}

/// 시스템 한글 글꼴을 egui에 더한다.
fn install_fonts(ctx: &egui::Context) {
    let Some((path, bytes)) = engine_platform::fonts::system_cjk_font() else {
        tracing::warn!("한글 글꼴을 찾지 못했습니다. 에디터의 한글이 네모로 보일 수 있습니다");
        return;
    };
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "cjk".to_owned(),
        std::sync::Arc::new(egui::FontData::from_owned(bytes)),
    );
    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        fonts
            .families
            .entry(family)
            .or_default()
            .push("cjk".to_owned());
    }
    ctx.set_fonts(fonts);
    tracing::debug!(path, "에디터 한글 글꼴");
}

fn shortcuts(ctx: &egui::Context, state: &EditorState, actions: &mut Vec<Action>) {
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

#[expect(clippy::too_many_arguments, reason = "툴바가 보여 주는 상태들")]
#[expect(
    clippy::too_many_lines,
    reason = "파일 메뉴(최근 파일 포함)·편집·기즈모·보기·Play 버튼 줄"
)]
fn toolbar(
    ui: &mut egui::Ui,
    doc: &EditorDoc,
    state: &mut EditorState,
    camera: &EditorCamera,
    (play, paused): (PlayState, bool),
    undo: Option<&str>,
    redo: Option<&str>,
    actions: &mut Vec<Action>,
) {
    egui::Panel::top("editor_toolbar").show(ui, |ui| {
        ui.horizontal(|ui| {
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
            ui.separator();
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
            ui.separator();
            for (mode, label, key) in [
                (GizmoMode::Move, "이동", "W"),
                (GizmoMode::Rotate, "회전", "E"),
                (GizmoMode::Scale, "크기", "R"),
            ] {
                ui.selectable_value(&mut state.gizmo, mode, label)
                    .on_hover_text(key);
            }
            ui.separator();
            let mut mode = camera.mode;
            ui.selectable_value(&mut mode, ViewMode::TwoD, "2D");
            ui.selectable_value(&mut mode, ViewMode::ThreeD, "3D");
            if mode != camera.mode {
                actions.push(Action::SetMode(mode));
            }
            ui.separator();
            match play {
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
            ui.separator();
            let title = doc
                .path
                .as_ref()
                .map_or_else(|| "(새 씬)".to_owned(), |p| p.display().to_string());
            ui.label(format!("{title}{}", if doc.dirty() { " *" } else { "" }));
        });
    });
    if !ui.ctx().memory(|m| m.focused().is_some()) {
        ui.ctx().input(|i| {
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

#[derive(Debug, Clone)]
struct EntityDrag(String);

fn hierarchy(
    ui: &mut egui::Ui,
    doc: &EditorDoc,
    state: &mut EditorState,
    camera: &EditorCamera,
    actions: &mut Vec<Action>,
) {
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
    ui.separator();
    egui::ScrollArea::vertical().show(ui, |ui| {
        let roots: Vec<String> = doc
            .shown()
            .entities
            .iter()
            .filter(|e| e.parent.as_ref().is_none_or(|p| doc.entity(p).is_none()))
            .map(|e| e.key.clone())
            .collect();
        for key in roots {
            tree_row(ui, doc, state, &key, 0, actions);
        }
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
    });
}

#[expect(
    clippy::too_many_lines,
    reason = "행 하나의 표시·끌어 놓기·오른쪽 클릭 메뉴"
)]
fn tree_row(
    ui: &mut egui::Ui,
    doc: &EditorDoc,
    state: &mut EditorState,
    key: &str,
    depth: usize,
    actions: &mut Vec<Action>,
) {
    if depth > 64 {
        return;
    }
    let Some(entity) = doc.entity(key) else {
        return;
    };
    let name = display_name(entity);
    let selected = state.is_selected(key);
    let instance = doc.raw_entity(key).and_then(|e| e.prefab.as_ref());
    let part = doc.is_part(key);
    let text = if instance.is_some() {
        egui::RichText::new(&name).color(egui::Color32::from_rgb(110, 170, 255))
    } else if part {
        egui::RichText::new(&name)
            .italics()
            .color(egui::Color32::from_rgb(140, 160, 190))
    } else {
        egui::RichText::new(&name)
    };
    let row = ui.horizontal(|ui| {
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
    });
    let label = row.inner;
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
    let response = row.response;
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
    label.context_menu(|ui| {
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
        ui.separator();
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
    });
    for child in doc.children(key) {
        tree_row(ui, doc, state, &child, depth + 1, actions);
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "프리팹 정보·컴포넌트별 편집·추가 메뉴를 한 패널에"
)]
fn inspector_panel(
    ui: &mut egui::Ui,
    doc: &EditorDoc,
    schema: &EditorSchema,
    state: &mut EditorState,
    actions: &mut Vec<Action>,
) {
    ui.heading("인스펙터");
    ui.weak(format!("스키마: {}", schema.source));
    ui.separator();
    let Some(key) = state.selected.clone() else {
        ui.label("엔티티를 고르세요 (계층 또는 뷰포트 클릭)");
        return;
    };
    let Some(entity) = doc.entity(&key).cloned() else {
        return;
    };
    let multi = !state.extra.is_empty();
    if multi {
        ui.colored_label(
            egui::Color32::from_rgb(110, 170, 255),
            format!(
                "{}개 선택 — 여기서 바꾼 필드는 같은 컴포넌트가 있는 선택 모두에 적용",
                state.extra.len() + 1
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
    if let Some(link) = doc.link(&key) {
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
        let removed = doc.removed_components(&key);
        if !removed.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.weak("뺀 컴포넌트:");
                for name in removed {
                    if ui.small_button(format!("{name} 되살리기")).clicked() {
                        actions.push(Action::RevertOverride {
                            key: key.clone(),
                            component: Some(name),
                        });
                    }
                }
            });
        }
    }
    if let Some(stored) = doc.component(&key, "Tilemap") {
        tile_palette(ui, schema, stored, state);
    }
    egui::ScrollArea::vertical().show(ui, |ui| {
        for (name, stored) in &entity.components {
            let id = format!("{key}/{name}");
            let overridden = doc.is_overridden(&key, name);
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
                .show(ui, |ui| {
                    let Some(type_key) = schema.component_type(name).map(str::to_owned) else {
                        ui.colored_label(
                            egui::Color32::from_rgb(230, 160, 60),
                            "스키마에 없는 컴포넌트 (게임을 --export-schema로 다시 실행)",
                        );
                        ui.monospace(engine_reflect::ron::to_string(stored));
                        return;
                    };
                    let mut full = schema.filled(name, stored);
                    if inspector::edit_value(ui, schema, &type_key, &mut full, &id) {
                        let label = format!("{key}.{name} 편집");
                        let value = schema.stored(name, &full);
                        actions.push(if multi {
                            Action::EditAll {
                                label,
                                key: key.clone(),
                                name: name.clone(),
                                value,
                                gesture: Some(id.clone()),
                            }
                        } else {
                            Action::Edit {
                                label,
                                op: EditOp::SetComponent {
                                    key: key.clone(),
                                    name: name.clone(),
                                    value: Some(value),
                                },
                                gesture: Some(id.clone()),
                            }
                        });
                    }
                });
            header.header_response.context_menu(|ui| {
                if overridden && ui.button("프리팹 값으로").clicked() {
                    actions.push(Action::RevertOverride {
                        key: key.clone(),
                        component: Some(name.clone()),
                    });
                    ui.close();
                }
                if overridden && ui.button("프리팹에 적용").clicked() {
                    actions.push(Action::ApplyOverride {
                        key: key.clone(),
                        component: Some(name.clone()),
                    });
                    ui.close();
                }
                if ui.button("컴포넌트 빼기").clicked() {
                    actions.push(Action::Edit {
                        label: format!("{key}.{name} 빼기"),
                        op: EditOp::SetComponent {
                            key: key.clone(),
                            name: name.clone(),
                            value: None,
                        },
                        gesture: None,
                    });
                    ui.close();
                }
            });
            if let Some(t) = schema
                .component_type(name)
                .and_then(|t| schema.type_schema(t))
                && !t.docs.is_empty()
            {
                header.header_response.on_hover_text(&t.docs);
            }
        }
        ui.separator();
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
                            key: key.clone(),
                            name: name.to_owned(),
                            value: Some(schema.new_component(name)),
                        },
                        gesture: None,
                    });
                    ui.close();
                }
            }
        });
    });
}

#[expect(clippy::too_many_arguments, reason = "뷰포트가 쓰는 상태들")]
#[expect(
    clippy::too_many_lines,
    reason = "카메라·선택·기즈모·놓기 입력을 한곳에서"
)]
fn viewport_panel(
    ui: &mut egui::Ui,
    world: &mut World,
    doc: &EditorDoc,
    schema: &EditorSchema,
    state: &mut EditorState,
    camera: &mut EditorCamera,
    proj: &Projection,
    actions: &mut Vec<Action>,
) {
    let rect = ui.max_rect();
    let response = ui.allocate_rect(rect, egui::Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    let mouse = response.hover_pos();

    let scroll = ui.ctx().input(|i| i.smooth_scroll_delta.y);
    if response.hovered() && scroll.abs() > 0.0 {
        let factor = (scroll * 0.002).exp();
        match camera.mode {
            ViewMode::TwoD => {
                if let Some(m) = mouse {
                    let before = proj.to_world_2d(m);
                    camera.zoom = (camera.zoom * factor).clamp(0.02, 64.0);
                    let after = Projection::new(camera, proj.screen).to_world_2d(m);
                    camera.center += before - after;
                }
            }
            ViewMode::ThreeD => camera.distance = (camera.distance / factor).clamp(0.2, 2000.0),
        }
    }
    let delta = response.drag_delta();
    let secondary = response.dragged_by(egui::PointerButton::Secondary);
    let middle = response.dragged_by(egui::PointerButton::Middle);
    match camera.mode {
        ViewMode::TwoD if secondary || middle => {
            camera.center -=
                glam::DVec2::new(f64::from(delta.x), f64::from(-delta.y)) / proj.points_per_unit();
        }
        ViewMode::ThreeD if secondary => {
            camera.yaw -= delta.x * 0.008;
            camera.pitch = (camera.pitch - delta.y * 0.008).clamp(-1.55, 1.55);
        }
        ViewMode::ThreeD if middle => {
            let (right, up) = proj.camera_axes();
            let k = proj.units_per_point(camera.target);
            camera.target += (-right * f64::from(delta.x) + up * f64::from(delta.y)) * k;
        }
        _ => {}
    }

    paint_grid(&painter, proj, camera);
    viewport::paint_markers(&painter, world, proj);

    let preview_entity = state.selected.as_ref().and_then(|k| {
        world
            .resource::<Preview>()
            .and_then(|p| p.entities.get(k).copied())
    });
    if let Some(entity) = preview_entity {
        viewport::paint_selection(&painter, world, proj, entity);
    }
    let extra_entities: Vec<(String, engine_ecs::Entity)> = state
        .extra
        .iter()
        .filter_map(|k| {
            world
                .resource::<Preview>()
                .and_then(|p| p.entities.get(k).copied())
                .map(|e| (k.clone(), e))
        })
        .collect();
    for (_, entity) in &extra_entities {
        viewport::paint_selection(&painter, world, proj, *entity);
    }
    let tile_mode = tile_brush(world, state, camera, proj, &response, &painter, actions)
        || terrain_brush(world, state, proj, &response, &painter);
    let gizmo_target = preview_entity
        .filter(|_| !tile_mode)
        .filter(|_| {
            state
                .selected
                .as_ref()
                .is_some_and(|k| doc.component(k, "Transform").is_some())
        })
        .and_then(|e| viewport::transforms_of(world, e).map(|t| (e, t)));
    let mut hot = None;
    if let (Some((_, (_, global, _))), Some(m)) = (&gizmo_target, mouse) {
        hot = viewport::hit_handle(proj, global.translation, state.gizmo, m);
    }
    let primary_started = response.drag_started_by(egui::PointerButton::Primary);
    if primary_started
        && let (Some((_, (local, global, parent))), Some(handle), Some(key)) =
            (&gizmo_target, hot, state.selected.clone())
    {
        let others = extra_entities
            .iter()
            .filter(|(k, _)| doc.component(k, "Transform").is_some())
            .filter_map(|(k, e)| {
                viewport::transforms_of(world, *e).map(|(l, _, _)| (k.clone(), *e, l))
            })
            .collect();
        state.drag = Some(GizmoDrag {
            key,
            handle,
            mode: state.gizmo,
            start_mouse: response.interact_pointer_pos().unwrap_or_default(),
            start_local: *local,
            start_global: *global,
            parent: *parent,
            others,
        });
    }
    if let Some(drag) = state.drag.clone() {
        let snap = ui.ctx().input(|i| i.modifiers.ctrl);
        if let (Some(m), Some((entity, _))) =
            (response.interact_pointer_pos().or(mouse), &gizmo_target)
        {
            let local = viewport::drag_transform(&drag, proj, m, snap);
            if let Some(t) = world.get_mut::<Transform>(*entity) {
                *t = local; // 미리 보기만 (문서는 놓을 때)
            }
            let moved: Vec<(String, Transform)> = drag
                .others
                .iter()
                .map(|(k, e, start)| {
                    let t = viewport::follow(&drag.start_local, &local, start);
                    if let Some(slot) = world.get_mut::<Transform>(*e) {
                        *slot = t;
                    }
                    (k.clone(), t)
                })
                .collect();
            if response.drag_stopped() {
                let verb = match drag.mode {
                    GizmoMode::Move => "이동",
                    GizmoMode::Rotate => "회전",
                    GizmoMode::Scale => "크기",
                };
                let label = if moved.is_empty() {
                    format!("{} {verb}", drag.key)
                } else {
                    format!("{} 외 {}개 {verb}", drag.key, moved.len())
                };
                let ops = std::iter::once((drag.key.clone(), local))
                    .chain(moved)
                    .map(|(key, t)| EditOp::SetComponent {
                        key,
                        name: "Transform".to_owned(),
                        value: Some(schema.stored("Transform", &t.to_value())),
                    })
                    .collect();
                actions.push(Action::Edit {
                    label,
                    op: EditOp::Batch(ops),
                    gesture: None,
                });
                state.drag = None;
            }
        } else {
            state.drag = None;
        }
    }
    if let Some((_, (_, global, _))) = &gizmo_target {
        let showing = state.drag.as_ref().map(|d| d.handle).or(hot);
        viewport::paint_gizmo(&painter, proj, global.translation, state.gizmo, showing);
    }

    if response.clicked_by(egui::PointerButton::Primary)
        && hot.is_none()
        && !tile_mode
        && let Some(m) = response.interact_pointer_pos()
    {
        let picked = viewport::pick(world, proj, m);
        let toggle = ui.ctx().input(|i| i.modifiers.command);
        actions.push(match picked {
            Some(key) if toggle => Action::ToggleSelect(key),
            picked => Action::Select(picked),
        });
    }

    if let Some(payload) = response.dnd_release_payload::<AssetPayload>() {
        let at = response
            .interact_pointer_pos()
            .or(mouse)
            .map_or(DVec3::ZERO, |m| match camera.mode {
                ViewMode::TwoD => {
                    let p = proj.to_world_2d(m);
                    DVec3::new(p.x, p.y, 0.0)
                }
                ViewMode::ThreeD => {
                    viewport::surface(world, proj, m).map_or_else(|| proj.ground(m), |(p, _)| p)
                }
            });
        if payload.importer == "scene" {
            actions.push(Action::Open(payload.path.clone().into()));
        } else {
            actions.push(Action::PlaceAsset {
                path: payload.path.clone(),
                uid: payload.uid.clone(),
                importer: payload.importer.clone(),
                at,
            });
        }
    }

    if let Some(error) = world.resource::<Preview>().and_then(|p| p.error.clone()) {
        painter.text(
            rect.left_top() + egui::vec2(8.0, 8.0),
            egui::Align2::LEFT_TOP,
            format!("미리 보기 실패: {error}"),
            egui::FontId::proportional(13.0),
            egui::Color32::from_rgb(255, 120, 90),
        );
    }
}

/// 인스펙터의 타일 붓: 켜기·층·범례 글자·지우개 (T = 켜고 끄기).
fn tile_palette(
    ui: &mut egui::Ui,
    schema: &EditorSchema,
    stored: &engine_reflect::Value,
    state: &mut EditorState,
) {
    let Ok(map) = engine::tilemap::Tilemap::from_value(&schema.filled("Tilemap", stored)) else {
        return;
    };
    ui.horizontal_wrapped(|ui| {
        let mut on = state.tile_brush.is_some();
        if ui.toggle_value(&mut on, "타일 붓 (T)").changed() {
            state.tile_brush = on.then_some(crate::TileBrush {
                layer: 0,
                symbol: map
                    .legend
                    .first()
                    .and_then(|l| l.symbol.chars().next())
                    .unwrap_or('.'),
                mode: crate::BrushMode::Point,
                anchor: None,
            });
        }
        let Some(brush) = &mut state.tile_brush else {
            return;
        };
        for (i, layer) in map.layers.iter().enumerate() {
            ui.selectable_value(&mut brush.layer, i, format!("층 {}", layer.name));
        }
        ui.end_row();
        ui.selectable_value(&mut brush.mode, crate::BrushMode::Point, "점");
        ui.selectable_value(&mut brush.mode, crate::BrushMode::Rect, "사각형");
        ui.selectable_value(&mut brush.mode, crate::BrushMode::Fill, "채우기");
        ui.end_row();
        for entry in &map.legend {
            if let Some(c) = entry.symbol.chars().next() {
                ui.selectable_value(&mut brush.symbol, c, format!("{c} ({})", entry.frame));
            }
        }
        ui.selectable_value(&mut brush.symbol, '.', "지우개");
    });
    ui.separator();
}

/// 타일 붓이 켜져 있고 선택이 타일맵이면 왼쪽 끌기로 칠한다. 칠하는 중이면 `true` (기즈모·클릭 선택 끔).
/// 지형 붓: 선택한 지형 위를 끌면 고친다 (Shift 낮추기, Ctrl 평평하게, Alt 칠하기). 붓이 켜져 있으면 `true`.
fn terrain_brush(
    world: &mut World,
    state: &mut EditorState,
    proj: &Projection,
    response: &egui::Response,
    painter: &egui::Painter,
) -> bool {
    use crate::terrain_tool::{TerrainMode, apply};
    let Some(mut brush) = state.terrain_brush else {
        return false;
    };
    let Some(entity) = state
        .selected
        .as_ref()
        .and_then(|k| {
            world
                .resource::<Preview>()
                .and_then(|p| p.entities.get(k).copied())
        })
        .filter(|e| world.get::<engine_terrain::Terrain>(*e).is_some())
    else {
        return false;
    };
    let Some(pos) = response.hover_pos() else {
        return true;
    };
    let Some((point, _)) = viewport::surface(world, proj, pos) else {
        return true;
    };
    painter.circle_stroke(
        pos,
        6.0,
        egui::Stroke::new(2.0, egui::Color32::from_rgb(120, 220, 120)),
    );
    if response.dragged_by(egui::PointerButton::Primary) || response.clicked() {
        let m = response.ctx.input(|i| i.modifiers);
        let mode = if m.alt {
            TerrainMode::Paint
        } else if m.command {
            TerrainMode::Flatten
        } else if m.shift {
            TerrainMode::Lower
        } else {
            TerrainMode::Raise
        };
        if apply(world, entity, mode, point, &mut brush) > 0
            && let Some(key) = state.selected.clone()
            && !state.terrain_edited.contains(&key)
        {
            state.terrain_edited.push(key);
        }
    } else {
        brush.flatten_to = None;
    }
    state.terrain_brush = Some(brush);
    true
}

fn tile_brush(
    world: &mut World,
    state: &mut EditorState,
    camera: &EditorCamera,
    proj: &Projection,
    response: &egui::Response,
    painter: &egui::Painter,
    actions: &mut Vec<Action>,
) -> bool {
    let Some(brush) = state.tile_brush else {
        return false;
    };
    let Some(key) = state.selected.clone() else {
        return false;
    };
    let entity = world
        .resource::<Preview>()
        .and_then(|p| p.entities.get(&key).copied());
    let found = entity.and_then(|e| {
        Some((
            world.get::<engine::tilemap::Tilemap>(e)?,
            *world.get::<GlobalTransform>(e)?,
        ))
    });
    let (Some((map, global)), ViewMode::TwoD) = (found, camera.mode) else {
        return false;
    };
    let scale = glam::DVec2::new(f64::from(global.scale.x), f64::from(global.scale.y));
    let cell = response
        .hover_pos()
        .or(response.interact_pointer_pos())
        .and_then(|m| map.cell_at((proj.to_world_2d(m) - global.translation.truncate()) / scale));
    if let Some((x, y)) = cell {
        let center = map.cell_center(x, y) * scale + global.translation.truncate();
        let half =
            glam::DVec2::new(f64::from(map.tile_size.x), f64::from(map.tile_size.y)) * scale / 2.0;
        let corners = [center - half, center + half].map(|p| proj.to_screen(p.extend(0.0)));
        if let [Some(a), Some(b)] = corners {
            painter.rect_stroke(
                egui::Rect::from_two_pos(a, b),
                0.0,
                egui::Stroke::new(2.0, egui::Color32::from_rgb(255, 220, 90)),
                egui::StrokeKind::Middle,
            );
        }
    }
    let primary = response.dragged_by(egui::PointerButton::Primary)
        || response.clicked_by(egui::PointerButton::Primary);
    if response.drag_started_by(egui::PointerButton::Primary)
        || response.clicked_by(egui::PointerButton::Primary)
    {
        state.tile_stroke += 1;
    }
    let gesture = Some(format!("tile-{}", state.tile_stroke));
    let paint = |cells: Vec<(usize, usize)>| Action::PaintTiles {
        key: key.clone(),
        layer: brush.layer,
        cells,
        symbol: brush.symbol,
        gesture: gesture.clone(),
    };
    match brush.mode {
        crate::BrushMode::Point => {}
        crate::BrushMode::Fill => {
            if response.clicked_by(egui::PointerButton::Primary)
                && let Some((x, y)) = cell
            {
                actions.push(paint(map.flood_cells(brush.layer, x, y)));
                actions.push(Action::EndGesture);
            }
            return true;
        }
        crate::BrushMode::Rect => {
            if response.drag_started_by(egui::PointerButton::Primary)
                && let Some(b) = &mut state.tile_brush
            {
                b.anchor = cell;
            }
            if let (Some(start), Some(end)) = (brush.anchor, cell)
                && response.drag_stopped()
            {
                actions.push(paint(rect_cells(start, end)));
                actions.push(Action::EndGesture);
                if let Some(b) = &mut state.tile_brush {
                    b.anchor = None;
                }
            }
            return true;
        }
    }
    if primary
        && let Some((x, y)) = cell
        && map.tile(brush.layer, x, y) != brush.symbol
    {
        actions.push(Action::PaintTiles {
            key,
            layer: brush.layer,
            cells: vec![(x, y)],
            symbol: brush.symbol,
            gesture: Some(format!("tile-{}", state.tile_stroke)),
        });
    }
    if response.drag_stopped() || response.clicked_by(egui::PointerButton::Primary) {
        actions.push(Action::EndGesture);
    }
    true
}

/// 두 칸을 모서리로 하는 사각형 안 칸들.
pub(crate) fn rect_cells(a: (usize, usize), b: (usize, usize)) -> Vec<(usize, usize)> {
    let (x0, x1) = (a.0.min(b.0), a.0.max(b.0));
    let (y0, y1) = (a.1.min(b.1), a.1.max(b.1));
    (y0..=y1)
        .flat_map(|y| (x0..=x1).map(move |x| (x, y)))
        .collect()
}

fn paint_grid(painter: &egui::Painter, proj: &Projection, camera: &EditorCamera) {
    let color = egui::Color32::from_white_alpha(18);
    let axis = egui::Color32::from_white_alpha(45);
    match camera.mode {
        ViewMode::TwoD => {
            let rect = painter.clip_rect();
            let mut step = 32.0;
            while step * proj.points_per_unit() < 16.0 {
                step *= 4.0;
            }
            let min = proj.to_world_2d(rect.left_bottom());
            let max = proj.to_world_2d(rect.right_top());
            let mut x = (min.x / step).floor() * step;
            while x <= max.x {
                if let (Some(a), Some(b)) = (
                    proj.to_screen(DVec3::new(x, min.y, 0.0)),
                    proj.to_screen(DVec3::new(x, max.y, 0.0)),
                ) {
                    painter.line_segment(
                        [a, b],
                        egui::Stroke::new(1.0, if x == 0.0 { axis } else { color }),
                    );
                }
                x += step;
            }
            let mut y = (min.y / step).floor() * step;
            while y <= max.y {
                if let (Some(a), Some(b)) = (
                    proj.to_screen(DVec3::new(min.x, y, 0.0)),
                    proj.to_screen(DVec3::new(max.x, y, 0.0)),
                ) {
                    painter.line_segment(
                        [a, b],
                        egui::Stroke::new(1.0, if y == 0.0 { axis } else { color }),
                    );
                }
                y += step;
            }
        }
        ViewMode::ThreeD => {
            let center = (camera.target / 1.0).round();
            let half = 20;
            for i in -half..=half {
                let f = f64::from(i);
                let c = if i == 0 { axis } else { color };
                let a = proj.to_screen(DVec3::new(center.x + f, 0.0, center.z - f64::from(half)));
                let b = proj.to_screen(DVec3::new(center.x + f, 0.0, center.z + f64::from(half)));
                if let (Some(a), Some(b)) = (a, b) {
                    painter.line_segment([a, b], egui::Stroke::new(1.0, c));
                }
                let a = proj.to_screen(DVec3::new(center.x - f64::from(half), 0.0, center.z + f));
                let b = proj.to_screen(DVec3::new(center.x + f64::from(half), 0.0, center.z + f));
                if let (Some(a), Some(b)) = (a, b) {
                    painter.line_segment([a, b], egui::Stroke::new(1.0, c));
                }
            }
        }
    }
}
