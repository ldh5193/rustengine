//! 렌더러 (wgpu): 2D 스프라이트·디버그 선을 그리고, 스크린숏과 GPU 시간을 제공한다.
//!
//! 규칙(설계 §4.11): wgpu 타입은 이 크레이트 밖으로 노출하지 않는다 — UE의 RHI 경계와 같은 역할.
//! 그릴 데이터(`Sprite`, `Camera2d`, `DebugDraw`)는 `engine_graphics`에 있다.
//!
//! ```text
//! Extract 스테이지  extract        월드 → ExtractedFrame (카메라 기준 f32, 정렬)
//! Render 스테이지   render_frame   ① 메인 텍스처에 그림 (clear → 스프라이트 일괄 → 디버그 선)
//!                                  ② 스크린숏 요청이 있으면 메인 텍스처 → PNG
//!                                  ③ 창 모드: 메인 텍스처 → 창 서피스 (헤드리스 --offscreen은 생략)
//!                                  GPU 타임스탬프로 ①~③ 시간 → FrameStats.gpu_ns
//! ```
//!
//! 렌더 스레드(M13, `RenderPipeline { enabled: true }`)가 켜지면 `render_frame`은 그리지 않고 프레임 데이터를
//! 렌더 스레드로 넘긴다 (`pipeline` 모듈).
//!
//! 일괄 처리(batching): z 순서로 정렬한 뒤 같은 이미지가 이어지는 스프라이트를 그리기 호출 하나로 묶는다
//! (UE의 "dynamic instancing"과 같은 발상).

mod extract;
mod graph;
mod pipeline;
mod render3d;
mod renderer;
mod shaders;

#[cfg(test)]
mod gpu_tests;

use std::path::PathBuf;

use engine_app::{App, AppExit, FrameStats, Plugin, Stage, request_exit};
use engine_asset::{Assets, Image};
use engine_ecs::World;
pub use engine_graphics::RenderPipeline;
use engine_graphics::{RendererAvailable, ScreenshotRequest};
use engine_window::{PrimaryWindow, WindowSize};

use crate::extract::ExtractedFrame;
use crate::renderer::{Renderer, TargetKind};

/// 렌더 대상.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderTarget {
    /// 주 창 (창이 만들어진 뒤 GPU를 초기화).
    Window,
    /// 창 없이 이 크기의 텍스처에 그린다 (헤드리스 스크린숏, CI).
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
            .add_systems(Stage::Extract, extract::extract)
            .add_systems(Stage::Extract, extract::extract_3d)
            .add_systems(Stage::Render, render_frame);
    }
}

fn init(world: &mut World, target: RenderTarget) -> bool {
    if world.contains_resource::<Renderer>() {
        return true;
    }
    let kind = match target {
        RenderTarget::Window => {
            let Some(window) = world.resource::<PrimaryWindow>().cloned() else {
                return false; // 아직 창이 없음 (첫 resumed 이전)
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
    match pollster::block_on(Renderer::new(kind)) {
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
        // 렌더러가 아직 없으면 메인 스레드에서 만든 뒤 렌더 스레드로 옮긴다 (창 핸들은 메인에 있다).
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

/// 그린 뒤(또는 그리지 못한) UI 프레임을 돌려놓는다. 다음 프레임의 UI 끝 단계가 텍스처 변경을 이어 붙인다.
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
