//! UI(egui) 그리기: 개발 도구는 화면(서피스)에, 게임 UI는 메인 텍스처에.

#[cfg(feature = "ui")]
use crate::gpu;
#[cfg(feature = "ui")]
use crate::output::MAIN_FORMAT;
use crate::output::MainTexture;

#[cfg(feature = "ui")]
pub(crate) type UiInput = engine_ui::UiFrame;
#[cfg(not(feature = "ui"))]
pub(crate) struct UiInput;

/// 이번 프레임의 UI 두 벌 (개발 도구는 화면에만, 게임 UI는 메인 텍스처에).
#[derive(Default)]
pub(crate) struct UiFrames {
    /// 개발 도구 (`engine_ui::UiFrame`).
    pub tools: Option<UiInput>,
    /// 게임 UI (`engine_ui::GameUiFrame`).
    pub game: Option<UiInput>,
}

/// UI를 그릴 곳.
#[cfg_attr(
    not(feature = "ui"),
    expect(dead_code, reason = "ui 기능이 꺼지면 그릴 곳을 읽는 쪽이 없다")
)]
pub(crate) struct UiTarget<'a> {
    pub texture: &'a wgpu::Texture,
    pub format: wgpu::TextureFormat,
    pub size: (u32, u32),
}

/// egui 렌더러 두 벌.
#[derive(Default)]
pub(crate) struct UiPainter {
    #[cfg(feature = "ui")]
    tools: Option<egui_wgpu::Renderer>,
    #[cfg(feature = "ui")]
    game: Option<egui_wgpu::Renderer>,
}

#[cfg(feature = "ui")]
impl UiPainter {
    /// 게임 UI 그리기 수.
    pub(crate) fn game_draws(game: Option<&UiInput>) -> u32 {
        game.map_or(0, |g| u32::try_from(g.primitives.len()).unwrap_or(u32::MAX))
    }

    /// 개발 도구 UI를 `target`의 sRGB가 아닌 뷰에 그린다. 먼저 제출할 명령 버퍼를 돌려준다.
    pub(crate) fn paint(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &UiTarget<'_>,
        ui: &mut UiInput,
    ) -> Vec<wgpu::CommandBuffer> {
        let format = target.format.remove_srgb_suffix();
        let screen = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [target.size.0, target.size.1],
            pixels_per_point: ui.pixels_per_point.max(0.1),
        };
        let renderer = self.tools.get_or_insert_with(|| {
            egui_wgpu::Renderer::new(device, format, egui_wgpu::RendererOptions::default())
        });
        let mut delta = std::mem::take(&mut ui.textures_delta);
        for (id, images) in &delta.set {
            for image in images {
                renderer.update_texture(device, queue, *id, image);
            }
        }
        let extra = renderer.update_buffers(device, queue, encoder, &ui.primitives, &screen);
        let view = target.texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(format),
            ..Default::default()
        });
        {
            let pass = gpu::color_pass(encoder, "ui", &view, wgpu::LoadOp::Load);
            renderer.render(&mut pass.forget_lifetime(), &ui.primitives, &screen);
        }
        for id in &delta.free {
            renderer.free_texture(id);
        }
        // 적용한 변경 목록을 clear 없이 버리면 egui가 패닉한다.
        delta.clear();
        ui.primitives.clear();
        extra
    }

    /// 게임 UI의 텍스처·버퍼를 올린다. 먼저 제출할 명령 버퍼를 돌려준다.
    pub(crate) fn prepare_game(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        main: &MainTexture,
        game: Option<&mut UiInput>,
    ) -> Vec<wgpu::CommandBuffer> {
        let Some(game) = game else {
            return Vec::new();
        };
        let screen = game_screen(main, game);
        let renderer = self.game.get_or_insert_with(|| {
            egui_wgpu::Renderer::new(
                device,
                MAIN_FORMAT.remove_srgb_suffix(),
                egui_wgpu::RendererOptions::default(),
            )
        });
        for (id, images) in &game.textures_delta.set {
            for image in images {
                renderer.update_texture(device, queue, *id, image);
            }
        }
        renderer.update_buffers(device, queue, encoder, &game.primitives, &screen)
    }

    /// 게임 UI를 메인 텍스처에 그린다.
    pub(crate) fn draw_game(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        main: &MainTexture,
        game: Option<&UiInput>,
    ) {
        let (Some(game), Some(renderer)) = (game, &self.game) else {
            return;
        };
        let view = main.texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(MAIN_FORMAT.remove_srgb_suffix()),
            ..Default::default()
        });
        let pass = gpu::color_pass(encoder, "ui_game pass", &view, wgpu::LoadOp::Load);
        renderer.render(
            &mut pass.forget_lifetime(),
            &game.primitives,
            &game_screen(main, game),
        );
    }

    /// 프레임 끝: 게임 UI가 버린 텍스처를 지운다.
    pub(crate) fn finish_game(&mut self, game: Option<&mut UiInput>) {
        let Some(game) = game else {
            return;
        };
        let mut delta = std::mem::take(&mut game.textures_delta);
        if let Some(renderer) = self.game.as_mut() {
            for id in &delta.free {
                renderer.free_texture(id);
            }
        }
        delta.clear();
        game.primitives.clear();
    }
}

#[cfg(feature = "ui")]
fn game_screen(main: &MainTexture, game: &UiInput) -> egui_wgpu::ScreenDescriptor {
    egui_wgpu::ScreenDescriptor {
        size_in_pixels: [main.width, main.height],
        pixels_per_point: game.pixels_per_point.max(0.1),
    }
}

#[cfg(not(feature = "ui"))]
#[expect(
    clippy::unused_self,
    reason = "ui 기능이 있는 빌드와 같은 시그니처: 호출부에 cfg를 흩뿌리지 않는다"
)]
impl UiPainter {
    pub(crate) fn game_draws(_game: Option<&UiInput>) -> u32 {
        0
    }

    pub(crate) fn paint(
        &mut self,
        _device: &wgpu::Device,
        _queue: &wgpu::Queue,
        _encoder: &mut wgpu::CommandEncoder,
        _target: &UiTarget<'_>,
        _ui: &mut UiInput,
    ) -> Vec<wgpu::CommandBuffer> {
        Vec::new()
    }

    pub(crate) fn prepare_game(
        &mut self,
        _device: &wgpu::Device,
        _queue: &wgpu::Queue,
        _encoder: &mut wgpu::CommandEncoder,
        _main: &MainTexture,
        _game: Option<&mut UiInput>,
    ) -> Vec<wgpu::CommandBuffer> {
        Vec::new()
    }

    pub(crate) fn draw_game(
        &self,
        _encoder: &mut wgpu::CommandEncoder,
        _main: &MainTexture,
        _game: Option<&UiInput>,
    ) {
    }

    pub(crate) fn finish_game(&mut self, _game: Option<&mut UiInput>) {}
}
