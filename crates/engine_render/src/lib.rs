//! 렌더러 (wgpu): 2D 스프라이트·디버그 선·3D를 그리고, 스크린숏과 GPU 시간을 제공한다. wgpu 타입은 밖으로 노출하지 않는다.

mod bloom;
mod extract;
mod gpu;
mod graph;
mod output;
mod pipeline;
mod renderer;
mod shader_source;
mod shaders;
mod textures;
mod three;
mod timer;
mod two;
mod ui;

#[cfg(test)]
mod gpu_tests;

use std::path::PathBuf;

use engine_app::{App, AppArgs, AppExit, FrameStats, Plugin, Stage};
use engine_asset::{Assets, Image};
use engine_ecs::World;
pub use engine_graphics::RenderPipeline;
use engine_graphics::{GpuAdapter, LoseDeviceRequest, RendererAvailable, ScreenshotRequest};
use engine_window::{PrimaryWindow, WindowScaleFactor, WindowSize};

use crate::extract::ExtractedFrame;
use crate::output::TargetKind;
use crate::renderer::Renderer;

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
            .add_systems(Stage::Extract, two::extract::extract_view)
            .add_systems(Stage::Extract, two::extract::extract)
            .add_systems(Stage::Extract, two::extract::extract_fx)
            .add_systems(Stage::Extract, two::extract::extract_fade)
            .add_systems(Stage::Extract, two::extract::extract_batches)
            .add_systems(Stage::Extract, two::extract::extract_lights)
            .add_systems(Stage::Extract, three::extract::extract_3d)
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

/// 이 컴퓨터의 GPU 어댑터를 엔진이 시도하는 순서대로 (진단용).
#[must_use]
pub fn adapters() -> Vec<GpuAdapter> {
    engine_platform::task::run(output::list_adapters())
        .take()
        .unwrap_or_default()
}

/// 그래픽 시작이 끝났는지 적어 두는 파일: 처음 몇 프레임을 그리면 지운다.
///
/// 드라이버가 시작 도중 프로세스를 죽이면 파일이 남아, 다음 실행이 다른 어댑터부터 시도한다.
struct GpuStartMarker {
    path: PathBuf,
    frames: u32,
}

/// 시작이 끝났다고 보는 프레임 수.
const START_FRAMES: u32 = 3;

/// 어댑터 고르기 조건: `--gpu`와, 창 모드면 지난 실행의 시작 표시 파일.
fn selection(world: &World, target: RenderTarget) -> output::Selection {
    let args = world.resource::<AppArgs>();
    let marker = args
        .filter(|_| target == RenderTarget::Window)
        .and_then(|a| a.log_dir.parent())
        .map(|dir| dir.join("gpu-start.txt"));
    output::Selection {
        want: args.and_then(|a| a.gpu.clone()),
        avoid: marker
            .as_ref()
            .and_then(|path| engine_platform::fs::read_text(path).ok()),
        marker,
    }
}

/// 처음 몇 프레임을 넘겼으면 시작 표시 파일을 지운다.
fn finish_start(world: &mut World) {
    let done = world.resource_mut::<GpuStartMarker>().is_some_and(|m| {
        m.frames += 1;
        m.frames > START_FRAMES
    });
    if done && let Some(marker) = world.remove_resource::<GpuStartMarker>() {
        let _ = engine_platform::fs::remove_file(&marker.path);
    }
}

/// 렌더러가 장치를 잃었는지 알리는 깃발 (렌더 스레드로 옮겨 가도 읽을 수 있게 따로 둔다).
struct GpuLost(std::sync::Arc<std::sync::atomic::AtomicBool>);

/// 그래픽을 시작하지 못했을 때 사용자에게 보이는 안내.
const GPU_START_FAILED: &str = "그래픽 장치를 시작하지 못했습니다. 그래픽 드라이버를 최신으로 업데이트한 뒤 다시 실행해 주세요.\nCould not start the graphics device. Please update your graphics driver and try again.";

/// 실행 중 그래픽 장치를 잃었을 때 사용자에게 보이는 안내.
const GPU_LOST: &str = "그래픽 장치와의 연결이 끊어졌습니다 (드라이버 재시작 또는 업데이트). 프로그램을 다시 실행해 주세요.\nThe graphics device was lost (driver restart or update). Please restart the program.";

/// 만드는 중인 렌더러 (웹에서 장치 요청을 기다리는 동안).
struct PendingRenderer(engine_platform::task::Pending<Result<Renderer, output::RenderError>>);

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
    let pending = if let Some(pending) = world.remove_resource::<PendingRenderer>() {
        pending
    } else {
        let selection = selection(world, target);
        if let Some(path) = selection.marker.clone() {
            world.insert_resource(GpuStartMarker { path, frames: 0 });
        }
        PendingRenderer(engine_platform::task::run(Renderer::new(kind, selection)))
    };
    let Some(result) = pending.0.take() else {
        world.insert_resource(pending);
        return false;
    };
    match result {
        Ok(renderer) => {
            let adapter = &renderer.gpu.adapter;
            world.insert_resource(RenderInfo {
                adapter: format!("{} ({})", adapter.name, adapter.backend),
                size: renderer.size(),
            });
            world.insert_resource(renderer.gpu.clone());
            world.insert_resource(GpuLost(std::sync::Arc::clone(&renderer.lost)));
            world.insert_resource(renderer);
            true
        }
        Err(error) => {
            tracing::error!(%error, "GPU 초기화 실패");
            if let Some(marker) = world.remove_resource::<GpuStartMarker>() {
                let _ = engine_platform::fs::remove_file(&marker.path);
            }
            engine_app::fatal(world, AppExit::Error(2), GPU_START_FAILED);
            false
        }
    }
}

/// 장치를 잃었으면 종료를 요청한다. 잃었으면 참.
fn device_lost(world: &mut World) -> bool {
    let lost = world
        .resource::<GpuLost>()
        .is_some_and(|l| l.0.load(std::sync::atomic::Ordering::Relaxed));
    if lost && !world.contains_resource::<engine_app::ExitRequest>() {
        engine_app::fatal(world, AppExit::Error(2), GPU_LOST);
    }
    lost
}

fn render_frame(world: &mut World) {
    if device_lost(world) {
        return;
    }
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
            finish_start(world);
        }
        return;
    }
    pipeline::stop(world);
    if !init(world, target) {
        return;
    }
    finish_start(world);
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
    let lose = world.remove_resource::<LoseDeviceRequest>().is_some();
    if let Some(renderer) = world.resource_mut::<Renderer>() {
        if lose {
            renderer.lose_device();
        }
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
pub(crate) fn take_ui(world: &mut World) -> ui::UiFrames {
    ui::UiFrames {
        tools: world.remove_resource::<engine_ui::UiFrame>(),
        game: world
            .remove_resource::<engine_ui::GameUiFrame>()
            .map(|g| g.0),
    }
}

#[cfg(feature = "ui")]
pub(crate) fn put_ui(world: &mut World, ui: ui::UiFrames) {
    if let Some(tools) = ui.tools {
        world.insert_resource(tools);
    }
    if let Some(game) = ui.game {
        world.insert_resource(engine_ui::GameUiFrame(game));
    }
}

#[cfg(not(feature = "ui"))]
pub(crate) fn take_ui(_world: &mut World) -> ui::UiFrames {
    ui::UiFrames::default()
}

#[cfg(not(feature = "ui"))]
pub(crate) fn put_ui(_world: &mut World, _ui: ui::UiFrames) {}
