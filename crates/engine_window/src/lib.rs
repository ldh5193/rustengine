//! 창과 OS 이벤트 루프 (winit).
//!
//! UE 대응: `FSlateApplication` + `SWindow`의 OS 메시지 펌프.
//! [`WindowPlugin`]은 App의 러너를 winit 이벤트 루프로 바꾼다. 메인 스레드가 OS 이벤트를 담당한다
//! (macOS·iOS 제약, 설계 §4.4).

use std::sync::Arc;

mod keymap;

use engine_app::{App, AppExit, Plugin};
use engine_ecs::World;
use engine_input::{InputEvent, InputQueue, Vec2};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalSize};
use winit::event::{ElementState, MouseScrollDelta, WindowEvent};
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

/// 창 이벤트 훅: 게임 입력보다 먼저 이벤트를 받는다 (인스펙터 UI 등). `true`를 돌려주면
/// 그 이벤트를 소비한 것으로 보고 게임 입력으로 넘기지 않는다 (UI 위에서 클릭해도 게임이 반응하지 않도록).
pub type WindowEventHook = Box<dyn FnMut(&mut World, &Window, &WindowEvent) -> bool + Send + Sync>;

/// 등록된 창 이벤트 훅 목록 리소스.
#[derive(Default)]
pub struct WindowEventHooks(pub Vec<WindowEventHook>);

/// 창을 열고 winit 이벤트 루프로 게임 루프를 돌리는 플러그인.
#[derive(Debug, Clone, Default)]
pub struct WindowPlugin {
    /// 창 설정.
    pub settings: WindowSettings,
}

impl Plugin for WindowPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(self.settings.clone());
        if !app.world().contains_resource::<WindowEventHooks>() {
            app.insert_resource(WindowEventHooks::default());
        }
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

impl WindowRunner {
    /// 훅을 돌린다. 하나라도 소비하면 `true`.
    fn run_hooks(&mut self, event: &WindowEvent) -> bool {
        let Some(window) = self.window.clone() else {
            return false;
        };
        let Some(mut hooks) = self.world().remove_resource::<WindowEventHooks>() else {
            return false;
        };
        let mut consumed = false;
        for hook in &mut hooks.0 {
            consumed |= hook(self.world(), &window, event);
        }
        self.world().insert_resource(hooks);
        consumed
    }

    /// 입력 이벤트를 엔진 입력 큐로 (명령의 합성 입력과 같은 큐).
    /// 훅(UI)이 소비한 이벤트(`consumed`)는 [`passes_when_consumed`]인 것(뗌·포커스 잃음)만 넘긴다.
    fn forward_input(&mut self, event: &WindowEvent, consumed: bool) {
        let Some(input) = to_input(event) else {
            return;
        };
        if consumed && !passes_when_consumed(&input) {
            return;
        }
        if let Some(queue) = self.world().resource::<InputQueue>() {
            queue.push(input);
        }
    }
}

/// UI가 이벤트를 소비해도 게임에 넘길 입력인가. 누름·휠·이동은 막고, 뗌·포커스 잃음·창 밖으로 나감은 넘긴다
/// (게임 위에서 누르고 UI 위에서 떼면 키·버튼이 눌린 채로 남지 않게).
fn passes_when_consumed(input: &InputEvent) -> bool {
    match input {
        InputEvent::Key { pressed, .. } | InputEvent::MouseButton { pressed, .. } => !pressed,
        InputEvent::FocusLost | InputEvent::MouseMoved(None) => true,
        InputEvent::MouseMoved(Some(_)) | InputEvent::Wheel(_) => false,
    }
}

/// winit 창 이벤트 → 엔진 입력 이벤트 (입력이 아니면 `None`).
#[expect(
    clippy::cast_possible_truncation,
    reason = "커서 좌표·휠 픽셀(f64)은 f32로 충분하다"
)]
fn to_input(event: &WindowEvent) -> Option<InputEvent> {
    let input = match event {
        WindowEvent::KeyboardInput { event, .. } => {
            let winit::keyboard::PhysicalKey::Code(code) = event.physical_key else {
                return None;
            };
            InputEvent::Key {
                key: keymap::key_code(code),
                pressed: event.state == ElementState::Pressed,
            }
        }
        WindowEvent::MouseInput { state, button, .. } => InputEvent::MouseButton {
            button: keymap::mouse_button(*button)?,
            pressed: *state == ElementState::Pressed,
        },
        WindowEvent::CursorMoved { position, .. } => {
            InputEvent::MouseMoved(Some(Vec2::new(position.x as f32, position.y as f32)))
        }
        WindowEvent::CursorLeft { .. } => InputEvent::MouseMoved(None),
        WindowEvent::MouseWheel { delta, .. } => InputEvent::Wheel(match delta {
            MouseScrollDelta::LineDelta(_, y) => *y,
            MouseScrollDelta::PixelDelta(p) => (p.y / 40.0) as f32,
        }),
        WindowEvent::Focused(false) => InputEvent::FocusLost,
        _ => return None,
    };
    Some(input)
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
        // 훅이 소비해도 창 자체의 일(닫기·크기·다시 그리기)은 한다. 소비는 게임 입력만 막는다.
        let consumed = self.run_hooks(&event);
        self.forward_input(&event, consumed);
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

#[cfg(test)]
mod tests {
    use engine_input::{InputEvent, KeyCode, MouseButton, Vec2};
    use winit::event::WindowEvent;

    use super::{passes_when_consumed, to_input};

    /// UI 위에서 뗀 키·버튼, 포커스 잃음은 게임에 넘긴다 (눌린 채 남지 않게). 누름·휠·이동은 막는다.
    #[test]
    fn consumed_events_still_release() {
        let key = |pressed| InputEvent::Key {
            key: KeyCode::W,
            pressed,
        };
        let button = |pressed| InputEvent::MouseButton {
            button: MouseButton::Left,
            pressed,
        };
        assert!(passes_when_consumed(&key(false)));
        assert!(passes_when_consumed(&button(false)));
        assert!(passes_when_consumed(&InputEvent::FocusLost));
        assert!(passes_when_consumed(&InputEvent::MouseMoved(None)));
        assert!(!passes_when_consumed(&key(true)));
        assert!(!passes_when_consumed(&button(true)));
        assert!(!passes_when_consumed(&InputEvent::Wheel(1.0)));
        assert!(!passes_when_consumed(&InputEvent::MouseMoved(Some(
            Vec2::ZERO
        ))));
        assert!(matches!(
            to_input(&WindowEvent::Focused(false)),
            Some(InputEvent::FocusLost)
        ));
        assert!(to_input(&WindowEvent::Focused(true)).is_none());
    }
}
