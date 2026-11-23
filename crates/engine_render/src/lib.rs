//! 렌더러 (wgpu).
//!
//! M0 범위: GPU 초기화와 화면을 한 색으로 지우기(clear)까지.
//! 규칙(설계 §4.11): wgpu 타입은 이 크레이트 밖으로 노출하지 않는다 — UE의 RHI 경계와 같은 역할.
//!
//! ```text
//! 매 프레임 Render 스테이지:
//!   서피스에서 이번 프레임 텍스처 얻기 → 커맨드 인코더 → 렌더 패스(LoadOp::Clear) → 제출 → present
//! ```

use engine_app::{App, AppExit, Plugin, Stage, request_exit};
use engine_ecs::World;
use engine_window::{PrimaryWindow, WindowSize};

/// 화면을 지울 색 (선형 RGB, 0..1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClearColor {
    /// 빨강.
    pub r: f32,
    /// 초록.
    pub g: f32,
    /// 파랑.
    pub b: f32,
}

impl Default for ClearColor {
    fn default() -> Self {
        Self {
            r: 0.05,
            g: 0.05,
            b: 0.08,
        }
    }
}

/// 렌더 플러그인. `Render` 스테이지에 프레임 그리기 시스템을 등록한다.
#[derive(Debug, Clone, Copy, Default)]
pub struct RenderPlugin;

impl Plugin for RenderPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(ClearColor::default());
        app.add_systems(Stage::Render, render_frame);
    }
}

#[derive(Debug, thiserror::Error)]
enum RenderError {
    #[error("서피스 생성 실패: {0}")]
    Surface(#[from] wgpu::CreateSurfaceError),
    #[error("GPU 어댑터를 찾지 못함: {0}")]
    Adapter(#[from] wgpu::RequestAdapterError),
    #[error("GPU 디바이스 생성 실패: {0}")]
    Device(#[from] wgpu::RequestDeviceError),
    #[error("이 어댑터는 창 서피스를 지원하지 않음")]
    UnsupportedSurface,
}

struct GpuState {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
}

impl GpuState {
    async fn new(window: PrimaryWindow, size: WindowSize) -> Result<Self, RenderError> {
        // 디스플레이 핸들은 GL/Wayland 백엔드에서만 필요하다 (DX12·Vulkan·Metal은 미사용).
        // 리눅스 Wayland 지원 시 winit의 OwnedDisplayHandle을 넘기도록 바꾼다.
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let surface = instance.create_surface(window.0)?;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: Some(&surface),
                ..Default::default()
            })
            .await?;
        let info = adapter.get_info();
        tracing::info!(
            adapter = %info.name,
            backend = ?info.backend,
            device_type = ?info.device_type,
            "GPU 어댑터 선택"
        );
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("engine device"),
                ..Default::default()
            })
            .await?;
        let mut config = surface
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .ok_or(RenderError::UnsupportedSurface)?;
        // 기본 설정은 백엔드마다 표시 모드가 다르다 (M0 측정: Vulkan=Fifo 60fps, DX12=Mailbox ~550fps).
        // 엔진이 명시적으로 수직 동기화를 고정해 어느 백엔드에서나 같은 동작을 보장한다.
        config.present_mode = wgpu::PresentMode::AutoVsync;
        surface.configure(&device, &config);
        tracing::info!(format = ?config.format, present_mode = ?config.present_mode, "서피스 구성");
        Ok(Self {
            surface,
            device,
            queue,
            config,
        })
    }

    fn resize(&mut self, size: WindowSize) {
        let unchanged = size.width == self.config.width && size.height == self.config.height;
        // 최소화하면 크기가 0이 된다. 0 크기 서피스는 구성할 수 없으므로 건너뛴다.
        if unchanged || size.width == 0 || size.height == 0 {
            return;
        }
        self.config.width = size.width;
        self.config.height = size.height;
        self.surface.configure(&self.device, &self.config);
        tracing::debug!(width = size.width, height = size.height, "서피스 크기 변경");
    }

    fn draw_clear(&mut self, color: ClearColor) {
        let (frame, suboptimal) = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame) => (frame, false),
            wgpu::CurrentSurfaceTexture::Suboptimal(frame) => (frame, true),
            // 창이 가려졌거나(최소화) 시간 초과: 이번 프레임만 건너뛴다.
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => return,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.device, &self.config);
                return;
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                tracing::warn!("서피스 텍스처 검증 오류로 이번 프레임을 건너뜁니다");
                return;
            }
        };
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("clear"),
            });
        {
            let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("clear pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: f64::from(color.r),
                            g: f64::from(color.g),
                            b: f64::from(color.b),
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
        }
        self.queue.submit([encoder.finish()]);
        self.queue.present(frame);
        if suboptimal {
            self.surface.configure(&self.device, &self.config);
        }
    }
}

fn render_frame(world: &mut World) {
    let Some(window) = world.resource::<PrimaryWindow>().cloned() else {
        return; // 아직 창이 없음 (첫 resumed 이전)
    };
    let size = world.resource::<WindowSize>().copied();
    let color = world.resource::<ClearColor>().copied().unwrap_or_default();

    if !world.contains_resource::<GpuState>() {
        let initial = size.unwrap_or(WindowSize {
            width: 1,
            height: 1,
        });
        match pollster::block_on(GpuState::new(window, initial)) {
            Ok(gpu) => {
                world.insert_resource(gpu);
            }
            Err(error) => {
                tracing::error!(%error, "GPU 초기화 실패");
                request_exit(world, AppExit::Error(2));
                return;
            }
        }
    }
    let Some(gpu) = world.resource_mut::<GpuState>() else {
        return;
    };
    if let Some(size) = size {
        gpu.resize(size);
    }
    gpu.draw_clear(color);
}
