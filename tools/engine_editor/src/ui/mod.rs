//! 에디터 화면: 툴바, 계층, 인스펙터, 에셋·로그, 뷰포트.

mod bottom;
mod brushes;
mod code_panel;
mod dialogs;
mod fonts;
mod grid;
mod hierarchy;
mod inspector_panel;
mod shortcuts;
mod tabs;
mod toolbar;
mod viewport_panel;

use engine_ecs::World;
use engine_ui::{UiContext, egui};

use crate::actions::{Action, PendingActions};
use crate::doc::EditorDoc;
use crate::schema::EditorSchema;
use crate::viewport::{EditorCamera, Projection};
use crate::{EditorState, PanelLayout};

pub(crate) use brushes::rect_cells;

/// 패널들이 함께 쓰는 이번 프레임의 문서·스키마·상태·카메라·동작 목록.
struct PanelCx<'a> {
    doc: &'a EditorDoc,
    schema: &'a EditorSchema,
    state: &'a mut EditorState,
    camera: &'a mut EditorCamera,
    actions: &'a mut Vec<Action>,
}

/// 에디터 UI (`Update`, 독점 시스템).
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
        fonts::install_fonts(&ctx);
        state.fonts_installed = true;
    }
    if (ctx.zoom_factor() - state.settings.ui_scale).abs() > 0.001 {
        ctx.set_zoom_factor(state.settings.ui_scale);
    }
    publish_assets(world, &ctx);
    let schema = EditorSchema::of(world);
    let status = toolbar::Status::of(world);
    let mut actions = Vec::new();

    shortcuts::global(&ctx, &doc, &mut state, &mut actions);
    import_dropped(&ctx, &state, &mut actions);
    let screen = ctx.content_rect().size();
    let proj = Projection::new(&camera, screen);
    state.screen = (screen.x, screen.y);

    let mut viewport_rect = None;
    ctx.root_ui(|ui| {
        let mut cx = PanelCx {
            doc: &doc,
            schema: &schema,
            state: &mut state,
            camera: &mut camera,
            actions: &mut actions,
        };
        viewport_rect = panels(ui, world, &mut cx, &status, &proj);
    });
    place_game_ui(world, &ctx, viewport_rect);
    dialogs::show(&ctx, &doc, &mut state, &mut actions);
    code_panel::show(&ctx, world, &mut actions);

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

/// 툴바·옆 패널·아래 패널·뷰포트를 차례로 그리고 뷰포트 영역을 돌려준다.
fn panels(
    ui: &mut egui::Ui,
    world: &mut World,
    cx: &mut PanelCx<'_>,
    status: &toolbar::Status,
    proj: &Projection,
) -> Option<egui::Rect> {
    toolbar::show(ui, cx, status);
    let layout = cx.state.layout;
    let force = std::mem::take(&mut cx.state.force_layout);
    let now = docked_panels(ui, world, cx, layout, force);
    let moved = |a: f32, b: f32| (a - b).abs() > 0.5;
    if !force
        && (moved(now.left, layout.left)
            || moved(now.right, layout.right)
            || moved(now.bottom, layout.bottom))
    {
        cx.state.layout = now;
        cx.state.layout_dirty = true;
    }
    let mut viewport_rect = None;
    egui::CentralPanel::no_frame().show(ui, |ui| {
        viewport_rect = Some(ui.max_rect());
        viewport_panel::show(ui, world, cx, proj);
    });
    viewport_rect
}

/// 계층·인스펙터·아래 패널을 그리고 지금 크기를 돌려준다.
fn docked_panels(
    ui: &mut egui::Ui,
    world: &mut World,
    cx: &mut PanelCx<'_>,
    layout: PanelLayout,
    force: bool,
) -> PanelLayout {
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
            hierarchy::show(ui, cx);
        })
        .response
        .rect
        .width();
    let right = sized(egui::Panel::right("editor_inspector"), layout.right)
        .resizable(true)
        .show(ui, |ui| {
            inspector_panel::show(ui, cx);
        })
        .response
        .rect
        .width();
    let bottom_panel = sized(egui::Panel::bottom("editor_bottom"), layout.bottom);
    let bottom = bottom_panel
        .resizable(true)
        .show(ui, |ui| {
            bottom::show(ui, world, cx);
        })
        .response
        .rect
        .height();
    PanelLayout {
        left,
        right,
        bottom,
    }
}

/// 인스펙터의 에셋 고르기 위젯이 읽는 에셋 목록 (경로, UID, 임포터).
#[derive(Debug, Clone, Default)]
pub(crate) struct AssetList(pub std::sync::Arc<Vec<(String, String, String)>>);

/// 에셋 색인이 바뀌었으면 목록을 UI 데이터에 다시 올린다.
fn publish_assets(world: &World, ctx: &egui::Context) {
    let Some(server) = world.resource::<engine_asset::AssetServer>() else {
        return;
    };
    let id = egui::Id::unique("editor_asset_list");
    let count = server.index().iter().count();
    let stale = ctx.data(|d| d.get_temp::<AssetList>(id).map(|l| l.0.len())) != Some(count);
    if stale {
        let list = server
            .index()
            .iter()
            .map(|e| (e.path.clone(), e.uid.clone(), e.importer.clone()))
            .collect();
        ctx.data_mut(|d| d.insert_temp(id, AssetList(std::sync::Arc::new(list))));
    }
}

/// 창에 떨어뜨린 바깥 파일들을 보고 있는 에셋 폴더로 들여온다.
fn import_dropped(ctx: &egui::Context, state: &EditorState, actions: &mut Vec<Action>) {
    let files: Vec<std::path::PathBuf> = ctx.input(|i| {
        i.raw
            .dropped_files
            .iter()
            .map(|f| f.path().to_path_buf())
            .collect()
    });
    if !files.is_empty() {
        actions.push(Action::ImportFiles {
            files,
            folder: state.folder.clone(),
        });
    }
}

/// 게임 UI(위젯) 미리 보기가 그려질 영역을 뷰포트에 맞춘다.
fn place_game_ui(world: &mut World, ctx: &egui::Context, viewport_rect: Option<egui::Rect>) {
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
}
