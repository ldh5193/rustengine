//! 즉시 모드 UI (egui) 통합. UE의 Slate/ImGui 플러그인에 해당 — 개발 도구와 간단한 게임 UI용.
//!
//! ```text
//! 창 이벤트 ──(훅)──► egui-winit ──► egui가 원하면 소비 (게임 입력으로 안 감: UI 위 클릭이 게임에 새지 않음)
//! First        ui_begin   RawInput → Context::begin_pass
//! Update...    아무 시스템이나 Res<UiContext>로 창·패널을 그린다
//! Extract      ui_end     Context::end_pass → 삼각형 목록(UiFrame) → engine_render가 화면 위에 그림
//! ```
//!
//! ```ignore
//! fn hud(ui: Res<UiContext>, players: Query<&Player>) {
//!     egui::Window::new("HUD").show(&ui.0, |ui| { ui.label(format!("동전 {}", ...)); });
//! }
//! ```
//!
//! 창이 없으면(헤드리스) 아무것도 하지 않는다 — `UiContext`는 있지만 패스가 열리지 않는다.
//! 예외: 헤드리스 `--offscreen`은 [`OffscreenUi`] 크기로 입력 없는 패스를 연다 — AI가 `render.screenshot {ui: true}`로
//! 개발 도구 화면(그래프 뷰 등)을 볼 수 있게.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

pub use egui;
use engine_app::{App, Plugin, Stage};
use engine_ecs::World;
use engine_window::{PrimaryWindow, WindowEventHooks};

/// egui 컨텍스트 리소스. 복제해도 같은 컨텍스트다.
#[derive(Clone, Default)]
pub struct UiContext(pub egui::Context);

impl UiContext {
    /// 이번 프레임에 UI 패스가 열려 있는지 (창 모드에서만 참). 닫혀 있을 때 그리면 무시된다.
    #[must_use]
    pub fn is_active(&self) -> bool {
        ACTIVE.load(Ordering::Relaxed)
    }
}

static ACTIVE: AtomicBool = AtomicBool::new(false);

/// 창 없이(헤드리스 오프스크린) UI 패스를 여는 화면 크기 (논리 포인트 = 픽셀). 이 리소스가 있으면 창이 없어도 UI가 돈다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OffscreenUi {
    /// 너비.
    pub width: u32,
    /// 높이.
    pub height: u32,
}

/// 이번 프레임의 UI 그리기 결과. 렌더러가 가져가 그린다.
#[derive(Default)]
pub struct UiFrame {
    /// 잘라낼 사각형이 붙은 삼각형 목록.
    pub primitives: Vec<egui::ClippedPrimitive>,
    /// 새로 올리거나 지울 텍스처 (글꼴 아틀라스 등). 렌더러가 그리지 못한 프레임의 것도 쌓인다.
    pub textures_delta: egui::TexturesDelta,
    /// 논리 포인트 → 물리 픽셀 배율 (Windows 배율 150%면 1.5).
    pub pixels_per_point: f32,
}

impl Drop for UiFrame {
    /// 렌더러가 적용하지 못한 텍스처 변경이 남아 있어도 종료할 수 있게 비운다 (egui는 적용 안 된 변경을 버리면 패닉).
    fn drop(&mut self) {
        self.textures_delta.clear();
    }
}

/// 게임 UI(`engine_widgets`)의 이번 프레임 그리기 결과. 개발 도구 UI([`UiFrame`])와 달리 **메인 텍스처에** 그려져
/// 스크린숏에 찍힌다 (렌더 그래프 `ui_game` 패스). 컨텍스트가 따로라 텍스처 번호도 따로다.
#[derive(Default)]
pub struct GameUiFrame(pub UiFrame);

/// 화면(창 또는 헤드리스 오프스크린)이 있어 UI를 그릴 곳이 있는지. 없으면 배치만 하고 삼각형은 만들지 않는다.
#[must_use]
pub fn has_screen(world: &World) -> bool {
    world.contains_resource::<PrimaryWindow>() || world.contains_resource::<OffscreenUi>()
}

/// 컨텍스트에 시스템 한글 글꼴을 더한다 (egui 기본 글꼴에는 한글이 없다). 찾지 못하면 `false`.
pub fn install_cjk_fonts(ctx: &egui::Context) -> bool {
    let Some((path, bytes)) = engine_platform::fonts::system_cjk_font() else {
        tracing::warn!("한글 글꼴을 찾지 못했습니다. UI의 한글이 네모로 보일 수 있습니다");
        return false;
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
    tracing::debug!(path, "UI 한글 글꼴");
    true
}

/// 창 입력 상태 (egui-winit). 훅과 시스템이 함께 쓴다.
#[derive(Clone, Default)]
struct WinitState(Arc<Mutex<Option<egui_winit::State>>>);

/// UI 기능. 창이 있을 때만 동작한다.
#[derive(Debug, Clone, Copy, Default)]
pub struct UiPlugin;

impl Plugin for UiPlugin {
    fn build(&self, app: &mut App) {
        let context = UiContext::default();
        let state = WinitState::default();
        app.insert_resource(context.clone())
            .insert_resource(state.clone())
            .add_systems(Stage::First, ui_begin)
            .add_systems(Stage::Extract, ui_end);
        let Some(hooks) = app.world_mut().resource_mut::<WindowEventHooks>() else {
            return; // 창 없는 빌드·헤드리스
        };
        hooks.0.push(Box::new(move |_world, window, event| {
            let mut guard = state.0.lock().unwrap_or_else(PoisonError::into_inner);
            let winit_state = guard.get_or_insert_with(|| {
                #[expect(clippy::cast_possible_truncation, reason = "화면 배율(1.0~4.0)")]
                let scale = window.scale_factor() as f32;
                egui_winit::State::new(
                    context.0.clone(),
                    egui::ViewportId::ROOT,
                    window,
                    Some(scale),
                    None,
                    None,
                )
            });
            winit_state.on_window_event(window, event).consumed
        }));
    }
}

fn ui_begin(world: &mut World) {
    if world.resource::<PrimaryWindow>().is_none()
        && let (Some(size), Some(context)) = (
            world.resource::<OffscreenUi>().copied(),
            world.resource::<UiContext>(),
        )
    {
        #[expect(clippy::cast_precision_loss, reason = "화면 크기(픽셀)는 f32로 정확")]
        let screen = egui::vec2(size.width as f32, size.height as f32);
        // 프레임 번호로 시계를 만든다: 게임이 멈춰 있어도(AI 조사 중) UI는 진행하고, 같은 프레임이면 같은 화면
        #[expect(clippy::cast_precision_loss, reason = "프레임 수 → 초")]
        let time = world
            .resource::<engine_time::Time>()
            .map_or(0.0, |t| t.frame() as f64 / 60.0);
        // 스크린숏이 중간 프레임(창이 서서히 나타나는 중)을 찍지 않게 애니메이션을 끈다
        context.0.all_styles_mut(|style| style.animation_time = 0.0);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)),
            time: Some(time),
            ..egui::RawInput::default()
        };
        context.0.begin_pass(input);
        ACTIVE.store(true, Ordering::Relaxed);
        return;
    }
    let (Some(window), Some(state), Some(context)) = (
        world.resource::<PrimaryWindow>(),
        world.resource::<WinitState>(),
        world.resource::<UiContext>(),
    ) else {
        return;
    };
    let mut guard = state.0.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(winit_state) = guard.as_mut() else {
        return; // 첫 창 이벤트 전
    };
    let input = winit_state.take_egui_input(&window.0);
    context.0.begin_pass(input);
    ACTIVE.store(true, Ordering::Relaxed);
}

fn ui_end(world: &mut World) {
    if !ACTIVE.swap(false, Ordering::Relaxed) {
        return;
    }
    let Some(context) = world.resource::<UiContext>().cloned() else {
        return;
    };
    let output = context.0.end_pass();
    // 창이 없으면(오프스크린) 커서·클립보드 같은 플랫폼 출력은 버린다
    if let (Some(window), Some(state)) = (
        world.resource::<PrimaryWindow>().cloned(),
        world.resource::<WinitState>().cloned(),
    ) && let Some(winit_state) = state
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
    {
        winit_state.handle_platform_output(&window.0, output.platform_output);
    }
    let primitives = context.0.tessellate(output.shapes, output.pixels_per_point);
    if world.resource::<UiFrame>().is_none() {
        world.insert_resource(UiFrame::default());
    }
    if let Some(frame) = world.resource_mut::<UiFrame>() {
        frame.primitives = primitives;
        frame.pixels_per_point = output.pixels_per_point;
        frame.textures_delta.append(output.textures_delta);
    }
}
