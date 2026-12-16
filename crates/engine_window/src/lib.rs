//! 창과 OS 이벤트 루프 (winit).

use std::sync::Arc;

#[cfg(feature = "gamepad")]
mod gamepad;
mod keymap;

use engine_app::{App, AppExit, Plugin};
use engine_ecs::World;
use engine_input::{InputEvent, InputQueue, Vec2};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalSize};
use winit::event::{ElementState, Ime, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::{Fullscreen, Window, WindowId};

/// 창 생성 설정.
#[derive(Debug, Clone)]
pub struct WindowSettings {
    /// 제목 표시줄 문자열.
    pub title: String,
    /// 논리 픽셀 너비.
    pub width: u32,
    /// 논리 픽셀 높이.
    pub height: u32,
    /// 창·작업 표시줄 아이콘 (너비, 높이, RGBA)
    pub icon: Option<(u32, u32, Vec<u8>)>,
    /// 전체 화면으로 시작한다.
    pub fullscreen: bool,
}

impl Default for WindowSettings {
    fn default() -> Self {
        Self {
            title: "rustengine".to_owned(),
            width: 1280,
            height: 720,
            icon: None,
            fullscreen: false,
        }
    }
}

/// 창 모드 리소스: 값을 바꾸면 다음 프레임에 창에 반영된다 (Alt+Enter도 이 값을 바꾼다).
///
/// 전체 화면은 테두리 없는 창을 모니터에 맞추는 방식이다 (화면 해상도를 바꾸지 않는다).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct WindowMode {
    /// 전체 화면인지.
    pub fullscreen: bool,
}

/// 요청한 논리 크기가 모니터보다 크면 비율을 지켜 모니터의 `MONITOR_FILL` 안으로 줄인다.
fn fit_to_monitor(want: (u32, u32), monitor: Option<(f64, f64)>) -> (u32, u32) {
    let Some((mw, mh)) = monitor else {
        return want;
    };
    let (w, h) = (f64::from(want.0), f64::from(want.1));
    let scale = (mw * MONITOR_FILL / w).min(mh * MONITOR_FILL / h);
    if scale >= 1.0 || scale <= 0.0 {
        return want;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "모니터 크기 안의 양수"
    )]
    let fitted = ((w * scale) as u32, (h * scale) as u32);
    (fitted.0.max(1), fitted.1.max(1))
}

/// 창이 모니터에서 차지할 수 있는 최대 비율 (제목 표시줄·작업 표시줄 여유).
const MONITOR_FILL: f64 = 0.9;

/// 주 창 리소스. 렌더러가 GPU 서피스를 만들 때 쓴다.
#[derive(Debug, Clone)]
pub struct PrimaryWindow(pub Arc<Window>);

/// 창 닫기를 앱이 직접 처리하게 한다: 이 리소스가 있으면 닫기 요청이 바로 끝내지 않고 `requested`만 켠다.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct CloseGuard {
    /// 닫기 요청이 왔는지 (앱이 처리한 뒤 끈다).
    pub requested: bool,
}

/// 주 창의 현재 크기(물리 픽셀).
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

/// 주 창의 화면 배율 (물리 픽셀 / 논리 픽셀, Retina = 2).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindowScaleFactor(pub f64);

/// 창 이벤트 훅. `true`를 돌려주면 이벤트를 소비해 게임 입력으로 넘기지 않는다.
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
    modifiers: ModifiersState,
    #[cfg(feature = "gamepad")]
    pads: Option<gamepad::GamepadReader>,
}

impl WindowRunner {
    /// [`WindowMode`]와 실제 창이 다르면 창을 맞춘다.
    fn apply_mode(&mut self) {
        let Some(window) = self.window.clone() else {
            return;
        };
        let want = self
            .world()
            .resource::<WindowMode>()
            .is_some_and(|m| m.fullscreen);
        if want != window.fullscreen().is_some() {
            window.set_fullscreen(want.then_some(Fullscreen::Borderless(None)));
            tracing::info!(fullscreen = want, "창 모드 변경");
        }
    }

    /// Alt+Enter면 전체 화면을 뒤집는다. 뒤집었으면 참.
    fn toggle_fullscreen(&mut self, event: &WindowEvent) -> bool {
        let WindowEvent::KeyboardInput { event, .. } = event else {
            return false;
        };
        let pressed = event.state == ElementState::Pressed && !event.repeat;
        if !pressed || !self.modifiers.alt_key() || event.logical_key != Key::Named(NamedKey::Enter)
        {
            return false;
        }
        if let Some(mode) = self.world().resource_mut::<WindowMode>() {
            mode.fullscreen = !mode.fullscreen;
        }
        true
    }

    fn world(&mut self) -> &mut World {
        self.app.world_mut()
    }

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

    fn forward_input(&mut self, event: &WindowEvent, consumed: bool) {
        if !consumed {
            self.forward_text(event);
        }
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

    fn forward_text(&mut self, event: &WindowEvent) {
        let text: Option<&str> = match event {
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                event.text.as_deref()
            }
            WindowEvent::Ime(Ime::Commit(text)) => Some(text.as_str()),
            _ => None,
        };
        let (Some(text), Some(queue)) = (text, self.world().resource::<InputQueue>()) else {
            return;
        };
        for c in text.chars().filter(|c| !c.is_control()) {
            queue.push(InputEvent::Text(c));
        }
    }
}

/// UI가 소비해도 게임에 넘길 입력인가 (뗌·포커스 잃음은 넘겨 눌린 채 남지 않게 한다).
fn passes_when_consumed(input: &InputEvent) -> bool {
    match input {
        InputEvent::Key { pressed, .. } | InputEvent::MouseButton { pressed, .. } => !pressed,
        InputEvent::FocusLost
        | InputEvent::MouseMoved(None)
        | InputEvent::PadButton { .. }
        | InputEvent::PadAxis { .. }
        | InputEvent::PadConnected { .. }
        | InputEvent::Text(_) => true,
        InputEvent::Touch { phase, .. } => !matches!(phase, engine_input::TouchPhase::Started),
        InputEvent::MouseMoved(Some(_)) | InputEvent::Wheel(_) => false,
    }
}

/// 픽셀 단위 휠 이동을 줄 수로 바꾸는 나눗수.
const PIXELS_PER_WHEEL_LINE: f64 = 40.0;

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
            MouseScrollDelta::PixelDelta(p) => (p.y / PIXELS_PER_WHEEL_LINE) as f32,
        }),
        WindowEvent::Focused(false) => InputEvent::FocusLost,
        WindowEvent::Touch(touch) => InputEvent::Touch {
            id: u32::try_from(touch.id & u64::from(u32::MAX)).unwrap_or(0),
            phase: match touch.phase {
                winit::event::TouchPhase::Started => engine_input::TouchPhase::Started,
                winit::event::TouchPhase::Moved => engine_input::TouchPhase::Moved,
                winit::event::TouchPhase::Ended => engine_input::TouchPhase::Ended,
                winit::event::TouchPhase::Cancelled => engine_input::TouchPhase::Cancelled,
            },
            position: Vec2::new(touch.location.x as f32, touch.location.y as f32),
        },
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
        let icon = settings.icon.and_then(|(w, h, rgba)| {
            winit::window::Icon::from_rgba(rgba, w, h)
                .map_err(|e| tracing::warn!(error = %e, "창 아이콘을 쓸 수 없습니다"))
                .ok()
        });
        let monitor = event_loop
            .primary_monitor()
            .or_else(|| event_loop.available_monitors().next());
        let (width, height) = fit_to_monitor(
            (settings.width, settings.height),
            monitor.as_ref().map(|m| {
                let size = m.size().to_logical::<f64>(m.scale_factor());
                (size.width, size.height)
            }),
        );
        let attributes = Window::default_attributes()
            .with_title(settings.title)
            .with_window_icon(icon)
            .with_fullscreen(settings.fullscreen.then_some(Fullscreen::Borderless(None)))
            .with_inner_size(LogicalSize::new(width, height));
        // 웹: 캔버스를 문서 body에 붙인다.
        #[cfg(target_arch = "wasm32")]
        let attributes = {
            use winit::platform::web::WindowAttributesExtWebSys;
            attributes.with_append(true)
        };
        match event_loop.create_window(attributes) {
            Ok(window) => {
                window.set_ime_allowed(true);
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
                self.world()
                    .insert_resource(WindowScaleFactor(window.scale_factor()));
                self.world().insert_resource(WindowMode {
                    fullscreen: settings.fullscreen,
                });
                window.request_redraw();
                self.window = Some(window);
            }
            Err(error) => {
                tracing::error!(%error, "창 생성 실패");
                engine_app::fatal(
                    self.world(),
                    AppExit::Error(1),
                    "창을 만들지 못했습니다.\nCould not create the window.",
                );
                self.exit = Some(AppExit::Error(1));
                event_loop.exit();
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        if let WindowEvent::ModifiersChanged(modifiers) = &event {
            self.modifiers = modifiers.state();
        }
        if self.toggle_fullscreen(&event) {
            return;
        }
        // 소비는 게임 입력만 막고, 창 자체의 일은 한다.
        let consumed = self.run_hooks(&event);
        self.forward_input(&event, consumed);
        match event {
            WindowEvent::CloseRequested => {
                tracing::info!("창 닫기 요청");
                if let Some(guard) = self.world().resource_mut::<CloseGuard>() {
                    guard.requested = true;
                } else {
                    self.exit = Some(AppExit::Success);
                    event_loop.exit();
                }
            }
            WindowEvent::Resized(size) => {
                self.world().insert_resource(WindowSize::from(size));
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.world()
                    .insert_resource(WindowScaleFactor(scale_factor));
            }
            WindowEvent::RedrawRequested => {
                #[cfg(feature = "gamepad")]
                if let (Some(pads), Some(queue)) =
                    (&mut self.pads, self.app.world().resource::<InputQueue>())
                {
                    pads.poll(queue);
                }
                self.apply_mode();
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
    #[cfg(feature = "gamepad")]
    let pads = gamepad::GamepadReader::open(app.world().resource::<InputQueue>());
    let runner = WindowRunner {
        app,
        window: None,
        exit: None,
        modifiers: ModifiersState::empty(),
        #[cfg(feature = "gamepad")]
        pads,
    };
    // 웹: 이벤트 루프를 브라우저에 맡기고 바로 돌아온다.
    #[cfg(target_arch = "wasm32")]
    {
        use winit::platform::web::EventLoopExtWebSys;
        event_loop.spawn_app(runner);
        return AppExit::Success;
    }
    #[cfg(not(target_arch = "wasm32"))]
    let mut runner = runner;
    #[cfg(not(target_arch = "wasm32"))]
    if let Err(error) = event_loop.run_app(&mut runner) {
        tracing::error!(%error, "이벤트 루프 오류");
        return AppExit::Error(1);
    }
    #[cfg(not(target_arch = "wasm32"))]
    runner.exit.unwrap_or(AppExit::Success)
}

#[cfg(test)]
mod tests {
    use engine_input::{InputEvent, KeyCode, MouseButton, Vec2};
    use winit::event::WindowEvent;

    use super::{passes_when_consumed, to_input};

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

#[cfg(test)]
mod fit_tests {
    use super::fit_to_monitor;

    #[test]
    fn window_larger_than_monitor_shrinks_keeping_aspect() {
        assert_eq!(
            fit_to_monitor((1280, 720), Some((1920.0, 1080.0))),
            (1280, 720)
        );
        assert_eq!(
            fit_to_monitor((1280, 720), Some((1024.0, 768.0))),
            (921, 518)
        );
        assert_eq!(fit_to_monitor((1280, 720), None), (1280, 720));
    }
}
