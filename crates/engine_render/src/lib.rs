//! 렌더러 (wgpu): 2D 스프라이트·디버그 선·3D를 그리고, 스크린숏과 GPU 시간을 제공한다. wgpu 타입은 밖으로 노출하지 않는다.

mod batches;
mod bloom;
mod decal;
mod extract;
mod fade;
mod gpu;
mod gpu_particles;
mod graph;
mod light2d;
mod material2d;
mod normals2d;
mod occlusion;
mod pipeline;
mod probe;
mod render3d;
mod renderer;
mod shaders;
mod ssao;
mod taa;
mod water;

#[cfg(test)]
mod gpu_tests;

use std::path::PathBuf;

use engine_app::{App, AppExit, FrameStats, Plugin, Stage, request_exit};
use engine_asset::{Assets, Image};
use engine_ecs::World;
pub use engine_graphics::RenderPipeline;
use engine_graphics::{RendererAvailable, ScreenshotRequest};
use engine_window::{PrimaryWindow, WindowScaleFactor, WindowSize};

use crate::extract::ExtractedFrame;
use crate::renderer::{Renderer, TargetKind};

/// 렌더 대상.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderTarget {
    /// 주 창.
    Window,
    /// 창 없이 이 크기의 텍스처에 그린다.
    Offscreen {
        /// 너비 (픽셀)
        width: u32,
        /// 높이 (픽셀)
        height: u32,
    },
}

/// 렌더 플러그인.
#[derive(Debug, Clone, Copy)]
pub struct RenderPlugin {
    /// 그릴 곳.
    pub target: RenderTarget,
}

impl Default for RenderPlugin {
    fn default() -> Self {
        Self {
            target: RenderTarget::Window,
        }
    }
}

/// 렌더러 정보 리소스 (진단·`engine.info`용).
#[derive(Debug, Clone)]
pub struct RenderInfo {
    /// GPU 이름과 백엔드.
    pub adapter: String,
    /// 화면 크기 (픽셀).
    pub size: (u32, u32),
}

impl Plugin for RenderPlugin {
    fn build(&self, app: &mut App) {
        if !app.world().contains_resource::<RenderPipeline>() {
            app.insert_resource(RenderPipeline::default());
        }
        app.insert_resource(ExtractedFrame::default())
            .insert_resource(RendererAvailable)
            .insert_resource(self.target)
            .add_systems(Stage::First, sync_viewport)
            .add_systems(Stage::Extract, extract::extract)
            .add_systems(Stage::Extract, extract::extract_fx)
            .add_systems(Stage::Extract, extract::extract_fade)
            .add_systems(Stage::Extract, extract::extract_batches)
            .add_systems(Stage::Extract, extract::extract_lights)
            .add_systems(Stage::Extract, extract::extract_3d)
            .add_systems(Stage::Render, render_frame);
    }
}

fn sync_viewport(world: &mut World) {
    let size = match world.resource::<RenderTarget>().copied() {
        Some(RenderTarget::Offscreen { width, height }) => Some((width, height, 1.0)),
        _ => world.resource::<WindowSize>().map(|s| {
            #[expect(clippy::cast_possible_truncation, reason = "화면 배율(1.0~4.0)")]
            let scale = world
                .resource::<WindowScaleFactor>()
                .map_or(1.0, |f| f.0 as f32);
            (s.width, s.height, scale)
        }),
    };
    if let (Some((width, height, scale)), Some(viewport)) =
        (size, world.resource_mut::<engine_graphics::Viewport>())
    {
        *viewport = engine_graphics::Viewport {
            width,
            height,
            scale,
        };
    }
}

/// 만드는 중인 렌더러 (웹에서 장치 요청을 기다리는 동안).
struct PendingRenderer(engine_platform::task::Pending<Result<Renderer, renderer::RenderError>>);

fn init(world: &mut World, target: RenderTarget) -> bool {
    if world.contains_resource::<Renderer>() {
        return true;
    }
    let kind = match target {
        RenderTarget::Window => {
            let Some(window) = world.resource::<PrimaryWindow>().cloned() else {
                return false;
            };
            let size = world
                .resource::<WindowSize>()
                .copied()
                .unwrap_or(WindowSize {
                    width: 1,
                    height: 1,
                });
            TargetKind::Window(window, size.width, size.height)
        }
        RenderTarget::Offscreen { width, height } => TargetKind::Offscreen(width, height),
    };
    // 웹은 장치 요청이 비동기라 결과가 올 때까지 프레임마다 다시 본다.
    let pending = match world.remove_resource::<PendingRenderer>() {
        Some(p) => p,
        None => PendingRenderer(engine_platform::task::run(Renderer::new(kind))),
    };
    let Some(result) = pending.0.take() else {
        world.insert_resource(pending);
        return false;
    };
    match result {
        Ok(renderer) => {
            world.insert_resource(RenderInfo {
                adapter: renderer.adapter.clone(),
                size: renderer.size(),
            });
            world.insert_resource(renderer);
            true
        }
        Err(error) => {
            tracing::error!(%error, "GPU 초기화 실패");
            request_exit(world, AppExit::Error(2));
            false
        }
    }
}

fn render_frame(world: &mut World) {
    let target = world
        .resource::<RenderTarget>()
        .copied()
        .unwrap_or(RenderTarget::Window);
    let pipelined = world
        .resource::<RenderPipeline>()
        .is_some_and(|p| p.enabled);
    if pipelined {
        // 렌더러는 메인 스레드에서 만든 뒤 렌더 스레드로 옮긴다 (창 핸들이 메인에 있다).
        if world.contains_resource::<pipeline::RenderThread>() || init(world, target) {
            pipeline::submit(world);
        }
        return;
    }
    pipeline::stop(world);
    if !init(world, target) {
        return;
    }
    let size = world.resource::<WindowSize>().copied();
    let screenshot: Option<(PathBuf, bool)> = world
        .remove_resource::<ScreenshotRequest>()
        .map(|r| (r.path, r.ui));
    let Some(frame) = world.remove_resource::<ExtractedFrame>() else {
        return;
    };
    let mut ui = take_ui(world);
    let images = world.remove_resource::<Assets<Image>>().unwrap_or_default();
    let models = world
        .remove_resource::<Assets<engine_graphics::GltfModel>>()
        .unwrap_or_default();
    let mut report = None;
    if let Some(renderer) = world.resource_mut::<Renderer>() {
        if let Some(size) = size {
            renderer.resize(size.width, size.height);
        }
        renderer.render(
            &frame,
            &images,
            &models,
            screenshot.as_ref().map(|(p, u)| (p.as_path(), *u)),
            &mut ui,
        );
        report = Some(renderer.report.clone());
        let gpu_ns = renderer.gpu_ns();
        let wait_ns = renderer.present_wait_ns();
        let render_size = renderer.size();
        if let Some(stats) = world.resource_mut::<FrameStats>() {
            stats.gpu_ns = gpu_ns;
            stats.present_wait_ns = wait_ns;
        }
        if let Some(info) = world.resource_mut::<RenderInfo>() {
            info.size = render_size;
        }
    }
    if let Some(mut report) = report {
        report.frame = world
            .resource::<engine_time::Time>()
            .map_or(0, engine_time::Time::frame);
        world.insert_resource(report);
    }
    world.insert_resource(frame);
    world.insert_resource(images);
    world.insert_resource(models);
    put_ui(world, ui);
}

#[cfg(feature = "ui")]
pub(crate) fn take_ui(world: &mut World) -> renderer::UiFrames {
    renderer::UiFrames {
        tools: world.remove_resource::<engine_ui::UiFrame>(),
        game: world
            .remove_resource::<engine_ui::GameUiFrame>()
            .map(|g| g.0),
    }
}

#[cfg(feature = "ui")]
pub(crate) fn put_ui(world: &mut World, ui: renderer::UiFrames) {
    if let Some(tools) = ui.tools {
        world.insert_resource(tools);
    }
    if let Some(game) = ui.game {
        world.insert_resource(engine_ui::GameUiFrame(game));
    }
}

#[cfg(not(feature = "ui"))]
pub(crate) fn take_ui(_world: &mut World) -> renderer::UiFrames {
    renderer::UiFrames::default()
}

#[cfg(not(feature = "ui"))]
pub(crate) fn put_ui(_world: &mut World, _ui: renderer::UiFrames) {}
