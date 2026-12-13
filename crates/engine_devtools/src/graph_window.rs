//! 그래프 창 (F4): 파일 고르기·저장·다시 읽기·맞춤, 검사 결과, 실행 표시. 노드 그리기는 [`crate::graph_view`].

use egui_snarl::ui::{SnarlStyle, SnarlWidget};
use engine_command::{Json, json};
use engine_ecs::World;
use engine_graph::{Catalog, GraphDoc, Layout, Severity};
use engine_ui::egui::{self, Color32};

use crate::graph_view::{Live, OpenGraph, Viewer, fit_transform};

/// 그래프 창 상태.
#[derive(Default)]
pub(crate) struct GraphWindow {
    pub open: bool,
    /// 다음 프레임에 열 파일 (에셋 폴더 기준).
    pub pending: Option<String>,
    /// 실행 상태를 보여 줄 엔티티 (없으면 이 트리를 쓰는 첫 엔티티).
    pub entity: Option<String>,
    pub current: Option<OpenGraph>,
    files: Vec<String>,
    live: Live,
    loaded_text: String,
    frames: u64,
}

#[derive(Debug, thiserror::Error)]
enum OpenError {
    #[error("{path}: {source}")]
    Read {
        path: String,
        source: std::io::Error,
    },
    #[error("{path}: {source}")]
    Parse {
        path: String,
        source: engine_graph::GraphError,
    },
}

fn load(world: &World, path: &str) -> Result<(GraphDoc, Layout, String), OpenError> {
    let text =
        engine_platform::fs::read_text(&engine_asset::AssetServer::resolve_path(world, path))
            .map_err(|source| OpenError::Read {
                path: path.to_owned(),
                source,
            })?;
    let doc = GraphDoc::parse(&text).map_err(|source| OpenError::Parse {
        path: path.to_owned(),
        source,
    })?;
    let layout = engine_platform::fs::read_text(&engine_asset::AssetServer::resolve_path(
        world,
        &engine_graph::layout_path(path),
    ))
    .ok()
    .and_then(|t| Layout::parse(&t).ok())
    .unwrap_or_default();
    Ok((doc, layout, text))
}

impl GraphWindow {
    /// 열려 있는 파일 경로.
    pub(crate) fn path(&self) -> Option<&str> {
        self.current.as_ref().map(|g| g.path.as_str())
    }

    fn open_file(&mut self, world: &World, path: &str) {
        let Some(catalog) = world.resource::<engine_graph::GraphCatalog>() else {
            return;
        };
        match load(world, path) {
            Ok((doc, layout, text)) => {
                self.current = Some(OpenGraph::new(path, doc, &layout, &catalog.0));
                self.loaded_text = text;
            }
            Err(message) => {
                tracing::warn!(%message, "그래프를 열 수 없습니다");
                if let Some(current) = &mut self.current {
                    current.message = message.to_string();
                }
            }
        }
    }

    fn save(&mut self, world: &World) {
        let Some(catalog) = world.resource::<engine_graph::GraphCatalog>() else {
            return;
        };
        let Some(graph) = &mut self.current else {
            return;
        };
        let (doc, mut layout) = graph.to_doc(catalog.0.domain(&graph.base.domain));
        layout.fill(&doc);
        let text = graph.dirty.then(|| doc.to_ron());
        let wrote = text
            .as_ref()
            .map_or(Ok(()), |text| {
                engine_platform::fs::write_output_file(
                    &engine_asset::AssetServer::resolve_path(world, &graph.path),
                    text.as_bytes(),
                )
            })
            .and_then(|()| {
                engine_platform::fs::write_output_file(
                    &engine_asset::AssetServer::resolve_path(
                        world,
                        &engine_graph::layout_path(&graph.path),
                    ),
                    layout.to_ron().as_bytes(),
                )
            });
        match wrote {
            Ok(()) => {
                graph.dirty = false;
                graph.layout_dirty = false;
                if let Some(text) = text {
                    "저장함 (실행 중인 트리는 다시 컴파일됨)".clone_into(&mut graph.message);
                    self.loaded_text = text;
                } else {
                    "레이아웃만 저장함 (그래프 파일은 그대로)".clone_into(&mut graph.message);
                }
                tracing::info!(path = graph.path, "그래프 저장");
            }
            Err(error) => graph.message = format!("저장 실패: {error}"),
        }
    }

    /// 실행 중 상태를 `bt.status`로 읽는다.
    fn poll_live(&mut self, world: &mut World) {
        let Some(path) = self.path().map(str::to_owned) else {
            return;
        };
        let entity = self.entity.clone().or_else(|| {
            crate::read(world, "bt.status", &Json::Null).and_then(|list| {
                list["trees"]
                    .as_array()?
                    .iter()
                    .find(|t| t["tree"] == path.as_str())
                    .and_then(|t| t["entity"].as_str().map(str::to_owned))
            })
        });
        self.live = Live::default();
        let Some(entity) = entity else {
            return;
        };
        let Some(status) = crate::read(world, "bt.status", &json!({ "entity": entity })) else {
            return;
        };
        self.live.entity = status["name"].as_str().map_or(entity, str::to_owned);
        self.live.active = status["active"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect();
        if let Some(nodes) = status["nodes"].as_object() {
            self.live.results = nodes
                .iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_owned())))
                .collect();
        }
    }
}

/// 그래프 창을 그린다.
pub(crate) fn graph_window(ctx: &egui::Context, world: &mut World, window: &mut GraphWindow) {
    if !window.open {
        return;
    }
    window.frames += 1;
    if let Some(path) = window.pending.take() {
        window.open_file(world, &path);
    }
    if window.files.is_empty() || window.frames % 120 == 1 {
        window.files = world
            .resource::<engine_asset::AssetServer>()
            .map_or_else(Vec::new, |s| {
                s.index()
                    .iter()
                    .filter(|e| e.importer == "graph")
                    .map(|e| e.path.clone())
                    .collect()
            });
    }
    if window.current.is_none()
        && let Some(first) = window.files.first().cloned()
    {
        window.open_file(world, &first);
    }
    if window.frames.is_multiple_of(30)
        && let Some(graph) = &window.current
        && !graph.dirty
        && let Ok(text) = engine_platform::fs::read_text(&engine_asset::AssetServer::resolve_path(
            world,
            &graph.path,
        ))
        && text != window.loaded_text
    {
        let path = graph.path.clone();
        window.open_file(world, &path);
    }
    window.poll_live(world);
    let Some(catalog) = world
        .resource::<engine_graph::GraphCatalog>()
        .map(|c| c.0.clone())
    else {
        return;
    };
    let mut open = window.open;
    let mut action = None;
    egui::Window::new("그래프 (F4)")
        .open(&mut open)
        .default_pos([40.0, 16.0])
        .default_size([1200.0, 680.0])
        .show(ctx, |ui| {
            action = contents(ui, window, &catalog);
        });
    window.open = open;
    match action {
        Some(Action::Save) => window.save(world),
        Some(Action::Open(path)) => window.open_file(world, &path),
        None => {}
    }
}

enum Action {
    Save,
    Open(String),
}

fn toolbar(
    ui: &mut egui::Ui,
    graph: &mut OpenGraph,
    files: &[String],
    live: &Live,
) -> Option<Action> {
    let mut action = None;
    ui.horizontal(|ui| {
        egui::ComboBox::from_id_salt("graph-file")
            .selected_text(&graph.path)
            .show_ui(ui, |ui| {
                for file in files {
                    if ui.selectable_label(*file == graph.path, file).clicked() {
                        action = Some(Action::Open(file.clone()));
                    }
                }
            });
        let unsaved = graph.dirty || graph.layout_dirty;
        let label = if unsaved { "저장 *" } else { "저장" };
        if ui.add_enabled(unsaved, egui::Button::new(label)).clicked() {
            action = Some(Action::Save);
        }
        if ui.button("다시 읽기").clicked() {
            action = Some(Action::Open(graph.path.clone()));
        }
        if ui.button("맞춤").clicked() {
            graph.fit_pending = true;
        }
        ui.separator();
        if live.entity.is_empty() {
            ui.label(egui::RichText::new("실행 중인 엔티티 없음").weak());
        } else {
            ui.label(format!("실행 표시: {}", live.entity));
        }
        if !graph.message.is_empty() {
            ui.separator();
            ui.label(egui::RichText::new(&graph.message).small());
        }
    });
    action
}

fn contents(ui: &mut egui::Ui, window: &mut GraphWindow, catalog: &Catalog) -> Option<Action> {
    let files = window.files.clone();
    let live = window.live.clone();
    let Some(graph) = &mut window.current else {
        ui.label("그래프 파일이 없습니다 (assets/**/*.bt.ron)");
        return None;
    };
    let action = toolbar(ui, graph, &files, &live);
    let errors = graph
        .issues
        .iter()
        .filter(|i| i.severity == Severity::Error)
        .count();
    let header = if graph.issues.is_empty() {
        egui::RichText::new("검사: 문제 없음").color(Color32::from_rgb(110, 200, 120))
    } else {
        let color = if errors > 0 {
            Color32::from_rgb(230, 90, 80)
        } else {
            Color32::from_rgb(230, 190, 80)
        };
        egui::RichText::new(format!(
            "검사: 오류 {errors}개, 경고 {}개",
            graph.issues.len() - errors
        ))
        .color(color)
    };
    egui::CollapsingHeader::new(header)
        .id_salt("graph-issues")
        .default_open(errors > 0)
        .show(ui, |ui| {
            for issue in &graph.issues {
                ui.label(egui::RichText::new(issue.to_string()).small());
            }
        });
    let domain = catalog.domain(&graph.base.domain);
    let rect = ui.available_rect_before_wrap();
    let fit = graph.fit_pending.then(|| fit_transform(&graph.snarl, rect));
    graph.fit_pending = false;
    let mut viewer = Viewer {
        domain,
        variables: &graph.base.variables,
        live: &live,
        changed: false,
        fit,
    };
    let style = SnarlStyle {
        collapsible: Some(false),
        ..SnarlStyle::new()
    };
    SnarlWidget::new()
        .id_salt(&graph.path)
        .style(style)
        .show(&mut graph.snarl, &mut viewer, ui);
    if viewer.changed {
        graph.dirty = true;
        let (doc, _) = graph.to_doc(domain);
        graph.issues = engine_graph::check(&doc, catalog);
    }
    let positions = graph.current_positions();
    if positions != graph.positions {
        graph.positions = positions;
        graph.layout_dirty = true;
    }
    action
}
