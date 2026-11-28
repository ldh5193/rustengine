//! 사람용 개발 도구 (egui): 월드 트리·인스펙터·콘솔·통계 오버레이. UE의 World Outliner + Details 패널 +
//! 콘솔 + `stat unit` 오버레이를 한 화면에 모은 것.
//!
//! **AI와 같은 함수를 쓴다** (설계 §5.1): 이 도구는 엔진 내부를 직접 건드리지 않는다.
//!
//! | 사람이 하는 일 | 실제로 실행되는 명령 (AI의 MCP 도구와 같음) |
//! |---|---|
//! | 트리에서 엔티티 보기 | `world.tree` |
//! | 인스펙터에서 값 보기 | `entity.get` |
//! | 인스펙터에서 값 바꾸기 | `component.set` (명령 큐 → 저널에 기록 → 재생 가능) |
//! | ⏸ / ▶ / ⏭ 버튼 | `time.pause` / `time.resume` / `time.step` |
//! | 콘솔에 입력 | 입력한 명령 그대로 |
//! | 통계 오버레이 | `stats.frame`, `stats.systems` |
//!
//! | 그래프 뷰(F4)의 실행 표시 | `bt.status` |
//!
//! 단축키: **F1** 개발 도구 열기·닫기, **F2** 통계 오버레이, **F4** 그래프 뷰, **백틱 키** 콘솔 입력으로 이동.

mod editor;
mod graph_view;
mod graph_window;

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};

use engine_app::{App, Plugin, Stage};
use engine_command::{
    Access, Command, CommandAppExt, CommandContext, CommandError, CommandQueue, CommandRegistry,
    CommandRequest, CommandResponse, Json, Source, codes, json,
};
use engine_ecs::{Entity, World};
use engine_graphics::{Color, DebugDraw, Sprite};
use engine_input::{KeyCode, Keys};
use engine_reflect::Reflect;
use engine_scene::TypeRegistry;
use engine_transform::GlobalTransform;
use engine_ui::{UiContext, egui};

/// 개발 도구 기능 (창 모드에서만 보인다).
#[derive(Debug, Clone, Copy, Default)]
pub struct DevtoolsPlugin;

impl Plugin for DevtoolsPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(DevtoolsState::default())
            .add_systems(Stage::PostUpdate, devtools_ui)
            .register_command::<DevtoolsSelect>()
            .register_command::<DevtoolsGraph>();
    }
}

/// 사람의 개발 도구 화면에서 엔티티를 골라 보여 준다 (패널을 열고 인스펙터에 표시, 화면에 하늘색 테두리).
/// AI가 찾은 것을 사람에게 가리킬 때 쓴다.
#[derive(Reflect, Default)]
pub struct DevtoolsSelect {
    /// 이름, 씬 키, 또는 ID
    entity: String,
}

impl Command for DevtoolsSelect {
    const NAME: &'static str = "devtools.select";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let entity = ctx.resolve_entity(&self.entity)?;
        let state = ctx
            .world
            .resource_mut::<DevtoolsState>()
            .ok_or_else(|| CommandError::new(codes::UNSUPPORTED, "개발 도구가 없는 빌드입니다"))?;
        state.open = true;
        state.selected = Some(entity.to_string());
        Ok(json!({ "selected": entity.to_string() }))
    }
}

/// 그래프 뷰(F4)를 연다: 그래프 파일을 노드 에디터로 보여 주고, 엔티티의 실행 중 노드를 강조한다 (UE BT 디버거).
/// AI가 헤드리스 `--offscreen`에서 연 뒤 `render.screenshot {"ui": true}`로 화면을 볼 수 있다.
#[derive(Reflect, Default)]
pub struct DevtoolsGraph {
    /// 에셋 폴더 기준 그래프 파일 (`ai/guard.bt.ron`). 없으면 지금 열린 것 또는 첫 그래프
    path: Option<String>,
    /// 실행 상태를 보여 줄 엔티티 (이름, 씬 키, ID). 없으면 이 트리를 쓰는 첫 엔티티
    entity: Option<String>,
    /// 참이면 창을 닫는다
    close: Option<bool>,
}

impl Command for DevtoolsGraph {
    const NAME: &'static str = "devtools.graph";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let entity = match &self.entity {
            Some(text) => Some(ctx.resolve_entity(text)?.to_string()),
            None => None,
        };
        let state = ctx
            .world
            .resource_mut::<DevtoolsState>()
            .ok_or_else(|| CommandError::new(codes::UNSUPPORTED, "개발 도구가 없는 빌드입니다"))?;
        if self.close == Some(true) {
            state.graph.open = false;
            return Ok(json!({ "open": false }));
        }
        state.graph.open = true;
        if self.path.is_some() {
            state.graph.pending.clone_from(&self.path);
        }
        state.graph.entity.clone_from(&entity);
        let path = self.path.or_else(|| state.graph.path().map(str::to_owned));
        Ok(json!({ "open": true, "path": path, "entity": entity }))
    }
}

/// 콘솔 한 줄.
#[derive(Debug, Clone)]
struct ConsoleLine {
    text: String,
    kind: LineKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LineKind {
    Input,
    Ok,
    Error,
}

/// 개발 도구 상태 리소스.
#[expect(clippy::struct_excessive_bools, reason = "UI 토글 상태 모음")]
pub struct DevtoolsState {
    /// 패널이 열려 있는지 (F1).
    pub open: bool,
    /// 통계 오버레이 (F2).
    pub stats: bool,
    filter: String,
    selected: Option<String>,
    input: String,
    focus_console: bool,
    console: Arc<Mutex<Vec<ConsoleLine>>>,
    history: Vec<String>,
    history_cursor: usize,
    command_names: Vec<String>,
    frame_ms: VecDeque<f32>,
    fonts_ready: bool,
    graph: graph_window::GraphWindow,
    /// 인스펙터에서 편집 중인 글 칸.
    text_edit: editor::TextBuffer,
}

impl Default for DevtoolsState {
    fn default() -> Self {
        Self {
            open: false,
            stats: false,
            filter: String::new(),
            selected: None,
            input: String::new(),
            focus_console: false,
            console: Arc::new(Mutex::new(Vec::new())),
            history: Vec::new(),
            history_cursor: 0,
            command_names: Vec::new(),
            frame_ms: VecDeque::with_capacity(GRAPH_FRAMES),
            fonts_ready: false,
            graph: graph_window::GraphWindow::default(),
            text_edit: editor::TextBuffer::default(),
        }
    }
}

const GRAPH_FRAMES: usize = 180;

/// 이번 프레임에 UI가 보낸 명령 (UI를 다 그린 뒤 큐에 넣는다).
#[derive(Default)]
struct Outbox(Vec<(String, Json, bool)>);

impl Outbox {
    /// 명령을 예약한다. `echo`면 콘솔에 결과를 남긴다.
    fn send(&mut self, method: &str, params: Json, echo: bool) {
        self.0.push((method.to_owned(), params, echo));
    }
}

/// 읽기 명령을 바로 실행한다 (조회는 프레임 상태를 바꾸지 않으므로 큐를 거치지 않는다).
fn read(world: &mut World, method: &str, params: &Json) -> Option<Json> {
    let registry = world.remove_resource::<CommandRegistry>()?;
    let result = registry.execute(world, Source::Local, method, params);
    world.insert_resource(registry);
    result.ok()
}

fn install_fonts(ctx: &egui::Context) {
    let Some((path, bytes)) = engine_platform::fonts::system_cjk_font() else {
        tracing::warn!("한글 글꼴을 찾지 못했습니다. 개발 도구의 한글이 네모로 보일 수 있습니다");
        return;
    };
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "cjk".to_owned(),
        Arc::new(egui::FontData::from_owned(bytes)),
    );
    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        fonts
            .families
            .entry(family)
            .or_default()
            .push("cjk".to_owned());
    }
    ctx.set_fonts(fonts);
    tracing::debug!(path, "개발 도구 한글 글꼴");
}

fn devtools_ui(world: &mut World) {
    let Some(ui_ctx) = world.resource::<UiContext>().cloned() else {
        return;
    };
    if !ui_ctx.is_active() {
        return;
    }
    let Some(mut state) = world.remove_resource::<DevtoolsState>() else {
        return;
    };
    let ctx = ui_ctx.0;
    if !state.fonts_ready {
        install_fonts(&ctx);
        state.fonts_ready = true;
    }
    if let Some(keys) = world.resource::<Keys>() {
        if keys.just_pressed(KeyCode::F1) {
            state.open = !state.open;
        }
        if keys.just_pressed(KeyCode::F2) {
            state.stats = !state.stats;
        }
        if keys.just_pressed(KeyCode::F4) {
            state.graph.open = !state.graph.open;
        }
        if keys.just_pressed(KeyCode::Backquote) {
            state.open = true;
            state.focus_console = true;
        }
    }
    let mut outbox = Outbox::default();

    if state.stats {
        // 열려 있으면 왼쪽 월드 패널 옆, 닫혀 있으면 화면 왼쪽 위.
        let left = if state.open { 275.0 } else { 8.0 };
        stats_overlay(&ctx, world, &mut state, left);
    }
    if state.open {
        if state.command_names.is_empty()
            && let Some(list) = read(world, "cmd.list", &Json::Null)
        {
            state.command_names = list["commands"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| c["name"].as_str().map(str::to_owned))
                .collect();
        }
        ctx.root_ui(|ui| {
            world_panel(ui, world, &mut state, &mut outbox);
            inspector_panel(ui, world, &mut state, &mut outbox);
            console_panel(ui, &mut state, &mut outbox);
        });
        highlight_selected(world, &state);
    }

    graph_window::graph_window(&ctx, world, &mut state.graph);

    flush(world, &state, outbox);
    world.insert_resource(state);
}

/// UI가 예약한 명령을 큐에 넣는다. 결과는 콘솔로 (요청했을 때만).
fn flush(world: &World, state: &DevtoolsState, outbox: Outbox) {
    let Some(sender) = world.resource::<CommandQueue>().map(CommandQueue::sender) else {
        return;
    };
    for (method, params, echo) in outbox.0 {
        let console = Arc::clone(&state.console);
        let reply: Option<engine_command::Reply> = echo.then(|| -> engine_command::Reply {
            Box::new(move |response: CommandResponse| {
                let line = match response.result {
                    Ok(value) => ConsoleLine {
                        text: format!(
                            "[f{}] {}",
                            response.frame,
                            serde_json::to_string_pretty(&value).unwrap_or_default()
                        ),
                        kind: LineKind::Ok,
                    },
                    Err(error) => ConsoleLine {
                        text: format!("[f{}] {error}", response.frame),
                        kind: LineKind::Error,
                    },
                };
                console
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(line);
            })
        });
        sender.send(CommandRequest {
            method,
            params,
            source: Source::Local,
            reply,
        });
    }
}

// ---------------------------------------------------------------- 왼쪽: 시간 + 월드 트리

fn world_panel(
    ui: &mut egui::Ui,
    world: &mut World,
    state: &mut DevtoolsState,
    outbox: &mut Outbox,
) {
    let time = read(world, "engine.info", &Json::Null).map(|i| i["time"].clone());
    egui::Panel::left("devtools_world")
        .default_size(260.0)
        .resizable(true)
        .show(ui, |ui| {
            ui.heading("월드");
            if let Some(time) = &time {
                let paused = time["paused"].as_bool().unwrap_or(false);
                ui.horizontal(|ui| {
                    if paused {
                        if ui.button("▶ 재개").clicked() {
                            outbox.send("time.resume", Json::Null, false);
                        }
                    } else if ui.button("‖ 멈춤").clicked() {
                        outbox.send("time.pause", Json::Null, false);
                    }
                    if ui.button("▷ 1프레임").clicked() {
                        outbox.send("time.step", json!({ "frames": 1 }), false);
                    }
                });
                let mut scale = time["scale"].as_f64().unwrap_or(1.0);
                if ui
                    .add(egui::Slider::new(&mut scale, 0.0..=4.0).text("배속"))
                    .changed()
                {
                    outbox.send("time.scale", json!({ "scale": scale }), false);
                }
                ui.label(format!(
                    "프레임 {}  ·  틱 {}  ·  {:.2}초",
                    time["frame"],
                    time["fixed_tick"],
                    time["elapsed_secs"].as_f64().unwrap_or(0.0)
                ));
            }
            ui.separator();
            ui.horizontal(|ui| {
                ui.label("검색");
                ui.text_edit_singleline(&mut state.filter);
            });
            egui::ScrollArea::vertical().show(ui, |ui| {
                if let Some(tree) = read(world, "world.tree", &Json::Null) {
                    let needle = state.filter.to_lowercase();
                    for node in tree["roots"].as_array().into_iter().flatten() {
                        tree_node(ui, node, &needle, &mut state.selected);
                    }
                }
            });
        });
}

fn node_label(node: &Json) -> String {
    let id = node["id"].as_str().unwrap_or("?");
    node["name"]
        .as_str()
        .map_or_else(|| id.to_owned(), |name| format!("{name}  ({id})"))
}

fn tree_node(ui: &mut egui::Ui, node: &Json, needle: &str, selected: &mut Option<String>) {
    let label = node_label(node);
    let id = node["id"].as_str().unwrap_or_default().to_owned();
    let children = node["children"].as_array();
    let matches = needle.is_empty() || label.to_lowercase().contains(needle);
    let is_selected = selected.as_deref() == Some(id.as_str());
    match children {
        Some(children) if !children.is_empty() => {
            let response = egui::CollapsingHeader::new(egui::RichText::new(label).strong())
                .id_salt(&id)
                .default_open(true)
                .show(ui, |ui| {
                    for child in children {
                        tree_node(ui, child, needle, selected);
                    }
                });
            if response.header_response.secondary_clicked()
                || response.header_response.double_clicked()
            {
                *selected = Some(id);
            }
            if is_selected {
                response.header_response.highlight();
            }
        }
        _ if matches && ui.selectable_label(is_selected, label).clicked() => {
            *selected = Some(id);
        }
        _ => {}
    }
}

// ---------------------------------------------------------------- 오른쪽: 인스펙터

fn inspector_panel(
    ui: &mut egui::Ui,
    world: &mut World,
    state: &mut DevtoolsState,
    outbox: &mut Outbox,
) {
    egui::Panel::right("devtools_inspector")
        .default_size(320.0)
        .resizable(true)
        .show(ui, |ui| {
            ui.heading("인스펙터");
            let Some(id) = state.selected.clone() else {
                ui.label("왼쪽 트리에서 엔티티를 고르세요.");
                return;
            };
            let Some(entity) = read(world, "entity.get", &json!({ "entity": id })) else {
                ui.label(format!("{id}: 엔티티가 없습니다 (삭제됐을 수 있음)"));
                state.selected = None;
                return;
            };
            ui.label(egui::RichText::new(node_label(&entity)).strong());
            if let Some(parent) = entity.get("parent") {
                ui.label(format!("부모: {}", node_label(parent)));
            }
            ui.separator();
            let Some(types) = world.resource::<TypeRegistry>() else {
                return;
            };
            egui::ScrollArea::vertical().show(ui, |ui| {
                for (name, value) in entity["components"].as_object().into_iter().flatten() {
                    let Some(registration) = types.get(name) else {
                        continue;
                    };
                    let info = registration.info().clone();
                    egui::CollapsingHeader::new(egui::RichText::new(name).strong())
                        .default_open(true)
                        .show(ui, |ui| {
                            if !info.docs.is_empty() {
                                ui.small(info.docs);
                            }
                            let mut edits =
                                editor::Edits::new(&mut state.text_edit, format!("{id}/{name}"));
                            editor::edit(ui, value, &info, String::new(), &mut edits);
                            queue_edits(outbox, &id, name, edits.list);
                        });
                }
            });
        });
}

/// 인스펙터에서 바뀐 칸을 `component.set` 명령으로 보낸다 — AI가 MCP로 보내는 것과 같은 명령.
fn queue_edits(outbox: &mut Outbox, entity: &str, component: &str, edits: Vec<(String, Json)>) {
    for (path, value) in edits {
        outbox.send(
            "component.set",
            json!({ "entity": entity, "component": component, "path": path, "value": value }),
            false,
        );
    }
}

/// 선택한 엔티티를 화면에 하늘색 사각형으로 표시한다 (트리와 화면을 이어 준다).
fn highlight_selected(world: &mut World, state: &DevtoolsState) {
    let Some(entity) = state.selected.as_deref().and_then(Entity::parse) else {
        return;
    };
    let Some(global) = world.get::<GlobalTransform>(entity).copied() else {
        return;
    };
    let size = world
        .get::<Sprite>(entity)
        .map_or(glam_size(16.0, 16.0), |s| {
            glam_size(f64::from(s.size.x), f64::from(s.size.y))
        });
    let scaled = size * global.scale.truncate().as_dvec2();
    if let Some(draw) = world.resource_mut::<DebugDraw>() {
        draw.rect(
            global.translation.truncate(),
            scaled + 4.0,
            Color::rgba(0.3, 0.8, 1.0, 1.0),
        );
    }
}

fn glam_size(x: f64, y: f64) -> engine_transform::DVec2 {
    engine_transform::DVec2::new(x, y)
}

// ---------------------------------------------------------------- 아래: 콘솔

fn console_panel(ui: &mut egui::Ui, state: &mut DevtoolsState, outbox: &mut Outbox) {
    egui::Panel::bottom("devtools_console")
        .default_size(220.0)
        .resizable(true)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading("콘솔");
                ui.small("명령 예: time.step {\"frames\": 1} · entity.get {\"entity\": \"Ghost\"} · cmd.list");
            });
            let lines = state
                .console
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            egui::ScrollArea::vertical()
                .max_height(ui.available_height() - 60.0)
                .stick_to_bottom(true)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for record in engine_diag::recent_logs(40) {
                        let color = match record.level {
                            "ERROR" => egui::Color32::from_rgb(255, 110, 110),
                            "WARN" => egui::Color32::from_rgb(255, 200, 90),
                            _ => egui::Color32::GRAY,
                        };
                        ui.colored_label(
                            color,
                            format!("f{:>6} {:5} {}: {}", record.frame, record.level, record.target, record.message),
                        );
                    }
                    for line in lines.iter().rev().take(30).rev() {
                        let color = match line.kind {
                            LineKind::Input => egui::Color32::from_rgb(140, 200, 255),
                            LineKind::Ok => egui::Color32::from_rgb(180, 230, 180),
                            LineKind::Error => egui::Color32::from_rgb(255, 120, 120),
                        };
                        ui.colored_label(color, egui::RichText::new(&line.text).monospace());
                    }
                });
            ui.horizontal(|ui| {
                ui.label(">");
                let response = ui.add(
                    egui::TextEdit::singleline(&mut state.input)
                        .desired_width(f32::INFINITY)
                        .hint_text("명령 (Enter 실행, ↑↓ 이전 명령)"),
                );
                if state.focus_console {
                    response.request_focus();
                    state.focus_console = false;
                }
                if response.has_focus() {
                    history_keys(ui, state);
                }
                if response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    submit(state, outbox);
                    response.request_focus();
                }
            });
            let prefix = state.input.split_whitespace().next().unwrap_or_default();
            if !prefix.is_empty() && !state.input.contains(' ') {
                let matches: Vec<&String> = state
                    .command_names
                    .iter()
                    .filter(|n| n.starts_with(prefix) && n.as_str() != prefix)
                    .take(8)
                    .collect();
                if !matches.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        for name in matches {
                            if ui.small_button(name).clicked() {
                                state.input = format!("{name} ");
                                state.focus_console = true;
                            }
                        }
                    });
                }
            }
        });
}

fn history_keys(ui: &egui::Ui, state: &mut DevtoolsState) {
    let (up, down) = ui.input(|i| {
        (
            i.key_pressed(egui::Key::ArrowUp),
            i.key_pressed(egui::Key::ArrowDown),
        )
    });
    if up && state.history_cursor > 0 {
        state.history_cursor -= 1;
        state.input.clone_from(&state.history[state.history_cursor]);
    }
    if down && state.history_cursor + 1 < state.history.len() {
        state.history_cursor += 1;
        state.input.clone_from(&state.history[state.history_cursor]);
    }
}

/// `method {json}` 한 줄을 명령으로 보낸다.
fn submit(state: &mut DevtoolsState, outbox: &mut Outbox) {
    let line = state.input.trim().to_owned();
    if line.is_empty() {
        return;
    }
    let (method, rest) = line.split_once(char::is_whitespace).unwrap_or((&line, ""));
    let push = |text: String, kind| {
        state
            .console
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(ConsoleLine { text, kind });
    };
    push(format!("> {line}"), LineKind::Input);
    let params = if rest.trim().is_empty() {
        Ok(Json::Null)
    } else {
        serde_json::from_str::<Json>(rest.trim())
    };
    match params {
        Ok(params) => outbox.send(method, params, true),
        Err(error) => push(format!("인자가 JSON이 아닙니다: {error}"), LineKind::Error),
    }
    state.history.push(line);
    state.history_cursor = state.history.len();
    state.input.clear();
}

// ---------------------------------------------------------------- 통계 오버레이

fn stats_overlay(ctx: &egui::Context, world: &mut World, state: &mut DevtoolsState, left: f32) {
    let Some(frame) = read(world, "stats.frame", &Json::Null) else {
        return;
    };
    let systems = read(world, "stats.systems", &json!({ "top": 5 }));
    #[expect(clippy::cast_possible_truncation, reason = "그래프 표시용")]
    let cpu = frame["cpu_ms"].as_f64().unwrap_or(0.0) as f32;
    if state.frame_ms.len() == GRAPH_FRAMES {
        state.frame_ms.pop_front();
    }
    state.frame_ms.push_back(cpu);

    egui::Window::new("통계")
        .anchor(egui::Align2::LEFT_TOP, [left, 8.0])
        .resizable(false)
        .collapsible(true)
        .default_width(260.0)
        .show(ctx, |ui| {
            let number = |key: &str| {
                frame[key]
                    .as_f64()
                    .map_or("-".to_owned(), |v| format!("{v:.2}"))
            };
            egui::Grid::new("stats_grid").num_columns(2).show(ui, |ui| {
                ui.label("FPS");
                ui.strong(number("fps"));
                ui.end_row();
                ui.label("CPU ms (평균 / 최대)");
                ui.strong(format!(
                    "{} / {}",
                    number("avg_cpu_ms"),
                    number("max_cpu_ms")
                ));
                ui.end_row();
                ui.label("GPU ms");
                ui.strong(number("gpu_ms"));
                ui.end_row();
                ui.label("vsync 대기 ms");
                ui.strong(number("vsync_wait_ms"));
                ui.end_row();
            });
            frame_graph(ui, &state.frame_ms);
            if let Some(systems) = systems {
                ui.separator();
                ui.small("느린 시스템 (평균 μs)");
                for s in systems["systems"].as_array().into_iter().flatten() {
                    let name = s["name"].as_str().unwrap_or_default();
                    let short = short_system_name(name);
                    ui.small(format!(
                        "{:>9.1}  {short}",
                        s["avg_us"].as_f64().unwrap_or(0.0)
                    ));
                }
            }
        });
}

/// `engine_render::render_frame` → `render_frame`, 클로저는 바깥 함수 이름으로.
fn short_system_name(name: &str) -> String {
    let parts: Vec<&str> = name
        .split("::")
        .filter(|p| !p.starts_with('{') && !p.starts_with('<'))
        .collect();
    parts
        .last()
        .map_or_else(|| name.to_owned(), |last| (*last).to_owned())
}

/// 최근 프레임 CPU 시간 막대그래프. 가로선 = 16.7ms (60fps 예산).
fn frame_graph(ui: &mut egui::Ui, samples: &VecDeque<f32>) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(240.0, 50.0), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 2.0, egui::Color32::from_black_alpha(120));
    let budget = 16.7_f32;
    let scale = rect.height() / (budget * 2.0);
    #[expect(clippy::cast_precision_loss, reason = "그래프 표시용")]
    let width = rect.width() / GRAPH_FRAMES as f32;
    for (i, &ms) in samples.iter().enumerate() {
        #[expect(clippy::cast_precision_loss, reason = "그래프 표시용")]
        let x = rect.left() + i as f32 * width;
        let h = (ms * scale).min(rect.height());
        let color = if ms > budget {
            egui::Color32::from_rgb(255, 120, 90)
        } else {
            egui::Color32::from_rgb(120, 200, 140)
        };
        painter.rect_filled(
            egui::Rect::from_min_max(
                egui::pos2(x, rect.bottom() - h),
                egui::pos2(x + width.max(1.0), rect.bottom()),
            ),
            0.0,
            color,
        );
    }
    let y = rect.bottom() - budget * scale;
    painter.hline(
        rect.x_range(),
        y,
        egui::Stroke::new(1.0, egui::Color32::from_white_alpha(80)),
    );
}

#[cfg(test)]
mod tests;
