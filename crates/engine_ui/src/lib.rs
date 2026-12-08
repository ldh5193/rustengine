//! egui 통합: 개발 도구 UI 컨텍스트·창 입력·그리기 결과. 헤드리스는 [`OffscreenUi`]가 있을 때만 패스를 연다.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

pub use egui;
use engine_app::{App, Plugin, Stage};
use engine_ecs::World;
use engine_platform::thread::ThreadBound;
use engine_window::{PrimaryWindow, WindowEventHooks};

/// egui 컨텍스트 리소스. 복제해도 같은 컨텍스트다.
#[derive(Clone, Default)]
pub struct UiContext(pub egui::Context);

impl UiContext {
    /// 이번 프레임에 UI 패스가 열려 있는지.
    #[must_use]
    pub fn is_active(&self) -> bool {
        ACTIVE.load(Ordering::Relaxed)
    }
}

static ACTIVE: AtomicBool = AtomicBool::new(false);

/// 창 없이(헤드리스 오프스크린) UI 패스를 열 화면 크기.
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
    /// 새로 올리거나 지울 텍스처.
    pub textures_delta: egui::TexturesDelta,
    /// 논리 포인트 → 물리 픽셀 배율 (Windows 배율 150%면 1.5).
    pub pixels_per_point: f32,
}

impl Drop for UiFrame {
    /// 적용 안 된 텍스처 변경을 버리면 egui가 패닉하므로 비운다.
    fn drop(&mut self) {
        self.textures_delta.clear();
    }
}

/// 게임 UI(`engine_widgets`) 그리기 결과. 메인 텍스처에 그려져 스크린숏에 찍힌다.
#[derive(Default)]
pub struct GameUiFrame(pub UiFrame);

/// UI를 그릴 화면(창 또는 오프스크린)이 있는지.
#[must_use]
pub fn has_screen(world: &World) -> bool {
    world.contains_resource::<PrimaryWindow>() || world.contains_resource::<OffscreenUi>()
}

/// 기본 글꼴 + 시스템 한글 글꼴(`"cjk"`, 있으면)을 비례·고정폭 글꼴 뒤에 붙인 정의. 한글 글꼴을 찾았는지도.
#[must_use]
pub fn cjk_font_definitions() -> (egui::FontDefinitions, bool) {
    let mut fonts = egui::FontDefinitions::default();
    let Some((path, bytes)) = engine_platform::fonts::system_cjk_font() else {
        tracing::warn!("한글 글꼴을 찾지 못했습니다. UI의 한글이 네모로 보일 수 있습니다");
        return (fonts, false);
    };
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
    tracing::debug!(path, "UI 한글 글꼴");
    (fonts, true)
}

/// 창 입력 상태 (egui-winit). 훅과 시스템이 함께 쓴다.
#[derive(Clone, Default)]
struct WinitState(Arc<Mutex<Option<ThreadBound<egui_winit::State>>>>);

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
            return;
        };
        hooks.0.push(Box::new(move |_world, window, event| {
            let mut guard = state.0.lock().unwrap_or_else(PoisonError::into_inner);
            let bound = guard.get_or_insert_with(|| {
                #[expect(clippy::cast_possible_truncation, reason = "화면 배율(1.0~4.0)")]
                let scale = window.scale_factor() as f32;
                ThreadBound::new(egui_winit::State::new(
                    context.0.clone(),
                    egui::ViewportId::ROOT,
                    window,
                    Some(scale),
                    None,
                    None,
                ))
            });
            bound
                .get_mut()
                .is_some_and(|winit_state| winit_state.on_window_event(window, event).consumed)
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
        #[expect(clippy::cast_precision_loss, reason = "프레임 수 → 초")]
        let time = world.resource::<engine_time::Time>().map_or(0.0, |t| {
            t.frame() as f64 / engine_time::Time::DEFAULT_FIXED_HZ as f64
        });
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
    let Some(winit_state) = guard.as_mut().and_then(ThreadBound::get_mut) else {
        return;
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
    if let (Some(window), Some(state)) = (
        world.resource::<PrimaryWindow>().cloned(),
        world.resource::<WinitState>().cloned(),
    ) && let Some(winit_state) = state
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
        .and_then(ThreadBound::get_mut)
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
