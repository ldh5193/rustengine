//! 창과 OS 이벤트 루프 (winit).
//!
//! UE 대응: `FSlateApplication` + `SWindow`의 OS 메시지 펌프.
//! [`WindowPlugin`]은 App의 러너를 winit 이벤트 루프로 바꾼다. 메인 스레드가 OS 이벤트를 담당한다
//! (macOS·iOS 제약, 설계 §4.4).

use std::sync::Arc;

use engine_app::{App, AppExit, Plugin};
use engine_ecs::World;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalSize};
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};

/// 창 생성 설정.
#[derive(Debug, Clone)]
pub struct WindowSettings {
    /// 제목 표시줄 문자열.
    pub title: String,
    /// 논리 픽셀 너비.
    pub width: u32,
    /// 논리 픽셀 높이.
    pub height: u32,
}

impl Default for WindowSettings {
    fn default() -> Self {
        Self {
            title: "rustengine".to_owned(),
            width: 1280,
            height: 720,
        }
    }
}

/// 주 창 리소스. 렌더러가 GPU 서피스를 만들 때 쓴다.
#[derive(Debug, Clone)]
pub struct PrimaryWindow(pub Arc<Window>);

/// 주 창의 현재 크기(물리 픽셀). 크기 변경 이벤트마다 갱신된다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowSize {
    /// 물리 픽셀 너비.
    pub width: u32,
    /// 물리 픽셀 높이.
    pub height: u32,
}

impl From<PhysicalSize<u32>> for WindowSize {
    fn from(size: PhysicalSize<u32>) -> Self {
        Self {
            width: size.width,
            height: size.height,
        }
    }
}

/// 창을 열고 winit 이벤트 루프로 게임 루프를 돌리는 플러그인.
#[derive(Debug, Clone, Default)]
pub struct WindowPlugin {
    /// 창 설정.
    pub settings: WindowSettings,
}

impl Plugin for WindowPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(self.settings.clone());
        app.set_runner(run_windowed);
    }
}

struct WindowRunner {
    app: App,
    window: Option<Arc<Window>>,
    exit: Option<AppExit>,
}

impl WindowRunner {
    fn world(&mut self) -> &mut World {
        self.app.world_mut()
    }
}

impl ApplicationHandler for WindowRunner {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let settings = self
            .app
            .world()
            .resource::<WindowSettings>()
            .cloned()
            .unwrap_or_default();
        let attributes = Window::default_attributes()
            .with_title(settings.title)
            .with_inner_size(LogicalSize::new(settings.width, settings.height));
        match event_loop.create_window(attributes) {
            Ok(window) => {
                let window = Arc::new(window);
                let size = WindowSize::from(window.inner_size());
                tracing::info!(
                    width = size.width,
                    height = size.height,
                    "창을 만들었습니다"
                );
                self.world()
                    .insert_resource(PrimaryWindow(Arc::clone(&window)));
                self.world().insert_resource(size);
                window.request_redraw();
                self.window = Some(window);
            }
            Err(error) => {
                tracing::error!(%error, "창 생성 실패");
                self.exit = Some(AppExit::Error(1));
                event_loop.exit();
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => {
                tracing::info!("창 닫기 요청");
                self.exit = Some(AppExit::Success);
                event_loop.exit();
            }
            WindowEvent::Resized(size) => {
                self.world().insert_resource(WindowSize::from(size));
            }
            WindowEvent::RedrawRequested => {
                self.app.update();
                if let Some(exit) = self.app.exit_status() {
                    tracing::info!(?exit, frame = engine_diag::frame(), "종료");
                    self.exit = Some(exit);
                    event_loop.exit();
                } else if let Some(window) = &self.window {
                    window.request_redraw();
                }
            }
            _ => {}
        }
    }
}

/// winit 이벤트 루프 러너. 창이 닫히거나 종료 요청이 올 때까지 돈다.
pub fn run_windowed(app: App) -> AppExit {
    let event_loop = match EventLoop::new() {
        Ok(event_loop) => event_loop,
        Err(error) => {
            tracing::error!(%error, "이벤트 루프 생성 실패");
            return AppExit::Error(1);
        }
    };
    event_loop.set_control_flow(ControlFlow::Poll);
    let mut runner = WindowRunner {
        app,
        window: None,
        exit: None,
    };
    if let Err(error) = event_loop.run_app(&mut runner) {
        tracing::error!(%error, "이벤트 루프 오류");
        return AppExit::Error(1);
    }
    runner.exit.unwrap_or(AppExit::Success)
}
