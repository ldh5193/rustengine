//! 출력 대상: 게임 화면 텍스처(메인)와 그것을 내보내는 곳 (창 서피스 또는 화면 없음), 스크린숏 읽기.

use std::io::BufWriter;
use std::path::Path;
use std::sync::Arc;

use engine_window::PrimaryWindow;

use crate::gpu;
use crate::shaders;
use crate::timer::TIMER_FEATURES;

/// 게임 화면 텍스처 형식 (sRGB).
pub(crate) const MAIN_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

#[derive(Debug, thiserror::Error)]
pub(crate) enum RenderError {
    #[error("서피스 생성 실패: {0}")]
    Surface(#[from] wgpu::CreateSurfaceError),
    #[error("GPU 어댑터를 찾지 못함: {0}")]
    Adapter(#[from] wgpu::RequestAdapterError),
    #[error("GPU 디바이스 생성 실패: {0}")]
    Device(#[from] wgpu::RequestDeviceError),
    #[error("이 어댑터는 창 서피스를 지원하지 않음")]
    UnsupportedSurface,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum ScreenshotError {
    #[error("{0}")]
    Poll(#[from] wgpu::PollError),
    #[error("{0}")]
    Channel(#[from] std::sync::mpsc::RecvError),
    #[error("{0}")]
    Map(#[from] wgpu::BufferAsyncError),
    #[error("{0}")]
    Range(#[from] wgpu::MapRangeError),
    #[error("{0}")]
    File(#[from] std::io::Error),
    #[error("{0}")]
    Png(#[from] png::EncodingError),
}

pub(crate) enum TargetKind {
    Window(PrimaryWindow, u32, u32),
    Offscreen(u32, u32),
}

enum Target {
    Surface {
        surface: wgpu::Surface<'static>,
        config: wgpu::SurfaceConfiguration,
        blit: Blit,
    },
    Offscreen,
}

struct Blit {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    bind_group: Option<wgpu::BindGroup>,
}

/// 게임 화면 텍스처.
pub(crate) struct MainTexture {
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    pub width: u32,
    pub height: u32,
}

/// 고른 어댑터와 연 장치.
pub(crate) struct Opened {
    pub surface: Option<wgpu::Surface<'static>>,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    /// 어댑터 이름·백엔드
    pub name: String,
    /// GPU 시간 측정 가능
    pub timestamps: bool,
}

/// 메인 텍스처와 내보내는 곳.
pub(crate) struct Output {
    target: Target,
    pub main: MainTexture,
}

impl Output {
    pub(crate) fn new(
        kind: TargetKind,
        surface: Option<wgpu::Surface<'static>>,
        adapter: &wgpu::Adapter,
        device: &wgpu::Device,
    ) -> Result<Self, RenderError> {
        let (target, width, height) = make_target(kind, surface, adapter, device)?;
        Ok(Self {
            target,
            main: MainTexture::new(device, width, height),
        })
    }

    pub(crate) fn size(&self) -> (u32, u32) {
        (self.main.width, self.main.height)
    }

    /// 창 서피스로 내보내는지 (아니면 화면 없음).
    pub(crate) fn presents(&self) -> bool {
        matches!(self.target, Target::Surface { .. })
    }

    /// 창 서피스의 형식과 크기.
    pub(crate) fn surface(&self) -> Option<(wgpu::TextureFormat, (u32, u32))> {
        match &self.target {
            Target::Surface { config, .. } => Some((config.format, (config.width, config.height))),
            Target::Offscreen => None,
        }
    }

    /// 창 크기가 바뀌었으면 서피스와 메인 텍스처를 다시 만든다. 바뀌었으면 참.
    pub(crate) fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32) -> bool {
        if width == 0 || height == 0 {
            return false;
        }
        let Target::Surface {
            surface, config, ..
        } = &mut self.target
        else {
            return false;
        };
        if config.width == width && config.height == height {
            return false;
        }
        config.width = width;
        config.height = height;
        surface.configure(device, config);
        self.main = MainTexture::new(device, width, height);
        tracing::debug!(width, height, "렌더 대상 크기 변경");
        true
    }

    /// 메인 텍스처를 새로 만든 뒤: 서피스로 복사하는 묶음을 다시 만든다.
    pub(crate) fn rebind(&mut self, device: &wgpu::Device, sampler: &wgpu::Sampler) {
        if let Target::Surface { blit, .. } = &mut self.target {
            blit.bind_group = Some(gpu::bind_group(
                device,
                "blit source",
                &blit.layout,
                &[
                    wgpu::BindingResource::TextureView(&self.main.view),
                    wgpu::BindingResource::Sampler(sampler),
                ],
            ));
        }
    }

    /// 메인 텍스처를 서피스의 이번 프레임 텍스처로 복사한다 (얻지 못하면 `None`).
    pub(crate) fn blit(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
    ) -> Option<wgpu::SurfaceTexture> {
        let Target::Surface {
            surface,
            config,
            blit,
        } = &self.target
        else {
            return None;
        };
        let frame = match surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame)
            | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                return None;
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                surface.configure(device, config);
                return None;
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                tracing::warn!("서피스 텍스처 검증 오류로 이번 프레임을 건너뜁니다");
                return None;
            }
        };
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let clear = wgpu::LoadOp::Clear(wgpu::Color::BLACK);
        let mut pass = gpu::color_pass(encoder, "blit to surface", &view, clear);
        if let Some(group) = &blit.bind_group {
            pass.set_pipeline(&blit.pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..3, 0..1);
        }
        drop(pass);
        Some(frame)
    }

    /// 메인 텍스처를 읽기용 버퍼로 복사한다 (행 길이는 256바이트 배수). 반환: (버퍼, 줄 바이트 수).
    pub(crate) fn copy_main(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
    ) -> (wgpu::Buffer, u32) {
        let unpadded = self.main.width * 4;
        let padded = unpadded.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
            * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let buffer = gpu::buffer(
            device,
            "screenshot readback",
            u64::from(padded) * u64::from(self.main.height),
            wgpu::BufferUsages::MAP_READ,
        );
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &self.main.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(self.main.height),
                },
            },
            self.main.extent(),
        );
        (buffer, padded)
    }

    /// `copy_main`의 버퍼를 PNG로 저장한다.
    pub(crate) fn save(
        &self,
        device: &wgpu::Device,
        buffer: &wgpu::Buffer,
        padded: u32,
        path: &Path,
    ) -> Result<(), ScreenshotError> {
        let (tx, rx) = std::sync::mpsc::channel();
        buffer.map_async(wgpu::MapMode::Read, .., move |result| {
            // 받는 쪽이 먼저 오류로 돌아갔으면 결과를 버려도 된다.
            let _ = tx.send(result);
        });
        device.poll(wgpu::PollType::wait_indefinitely())?;
        rx.recv()??;
        let (width, height) = self.size();
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        {
            let data = buffer.get_mapped_range(..)?;
            for row in data.chunks(padded as usize).take(height as usize) {
                pixels.extend_from_slice(&row[..(width * 4) as usize]);
            }
        }
        buffer.unmap();
        let file = engine_platform::fs::create_output_file(path)?;
        let mut encoder = png::Encoder::new(BufWriter::new(file), width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .and_then(|mut writer| writer.write_image_data(&pixels))?;
        Ok(())
    }
}

impl MainTexture {
    fn new(device: &wgpu::Device, width: u32, height: u32) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("main color"),
            size: wgpu::Extent3d {
                width: width.max(1),
                height: height.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: MAIN_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[MAIN_FORMAT.remove_srgb_suffix()],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        Self {
            texture,
            view,
            width: width.max(1),
            height: height.max(1),
        }
    }

    fn extent(&self) -> wgpu::Extent3d {
        wgpu::Extent3d {
            width: self.width,
            height: self.height,
            depth_or_array_layers: 1,
        }
    }
}

impl Blit {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let layout = gpu::texture_layout(device, "blit layout");
        let module = gpu::shader(device, "blit", &[shaders::FULLSCREEN_UV_VS, shaders::BLIT]);
        let target = gpu::color_target(format, None);
        Self {
            pipeline: gpu::fullscreen_pipeline(
                device,
                "blit",
                &[&layout],
                &module,
                "fs_main",
                target,
            ),
            layout,
            bind_group: None,
        }
    }
}

pub(crate) async fn open_device(kind: &TargetKind) -> Result<Opened, RenderError> {
    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let surface = match kind {
        TargetKind::Window(window, ..) => Some(instance.create_surface(Arc::clone(&window.0))?),
        TargetKind::Offscreen(..) => None,
    };
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: surface.as_ref(),
            ..Default::default()
        })
        .await?;
    let (name, timestamps) = describe_adapter(&adapter);
    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor {
            label: Some("engine device"),
            required_features: if timestamps {
                TIMER_FEATURES
            } else {
                wgpu::Features::empty()
            },
            ..Default::default()
        })
        .await?;
    Ok(Opened {
        surface,
        adapter,
        device,
        queue,
        name,
        timestamps,
    })
}

fn make_target(
    kind: TargetKind,
    surface: Option<wgpu::Surface<'static>>,
    adapter: &wgpu::Adapter,
    device: &wgpu::Device,
) -> Result<(Target, u32, u32), RenderError> {
    let made = match (kind, surface) {
        (TargetKind::Window(_, width, height), Some(surface)) => {
            let mut config = surface
                .get_default_config(adapter, width.max(1), height.max(1))
                .ok_or(RenderError::UnsupportedSurface)?;
            config.present_mode = wgpu::PresentMode::AutoVsync;
            // egui는 감마 공간 출력을 기대하므로 sRGB가 아닌 뷰도 허용한다.
            config.view_formats = vec![config.format.remove_srgb_suffix()];
            surface.configure(device, &config);
            tracing::info!(format = ?config.format, present_mode = ?config.present_mode, "서피스 구성");
            let blit = Blit::new(device, config.format);
            let (w, h) = (config.width, config.height);
            (
                Target::Surface {
                    surface,
                    config,
                    blit,
                },
                w,
                h,
            )
        }
        (TargetKind::Offscreen(width, height), _)
        | (TargetKind::Window(_, width, height), None) => (Target::Offscreen, width, height),
    };
    Ok(made)
}

/// 어댑터 이름(백엔드 포함)과 GPU 시간 측정 가능 여부를 알리고 돌려준다.
fn describe_adapter(adapter: &wgpu::Adapter) -> (String, bool) {
    let info = adapter.get_info();
    let timestamps = adapter.features().contains(TIMER_FEATURES);
    tracing::info!(
        adapter = %info.name,
        backend = ?info.backend,
        device_type = ?info.device_type,
        gpu_timing = timestamps,
        "GPU 어댑터 선택"
    );
    (format!("{} ({:?})", info.name, info.backend), timestamps)
}

/// 메인 텍스처에 알파로 섞는 색 대상.
pub(crate) fn alpha_target() -> wgpu::ColorTargetState {
    gpu::color_target(MAIN_FORMAT, Some(wgpu::BlendState::ALPHA_BLENDING))
}

/// 디버그 선 파이프라인 (메인 텍스처에 알파로 섞는다). `attributes` = 정점 한 줄.
pub(crate) fn line_pipeline(
    device: &wgpu::Device,
    label: &str,
    source: &str,
    camera: &wgpu::BindGroupLayout,
    attributes: &[wgpu::VertexAttribute],
    depth_stencil: wgpu::DepthStencilState,
) -> wgpu::RenderPipeline {
    let module = gpu::shader(device, label, &[source]);
    let layout = gpu::pipeline_layout(device, label, &[camera]);
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(gpu::packed_vertices(
                attributes,
                wgpu::VertexStepMode::Vertex,
            ))],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::LineList,
            ..Default::default()
        },
        depth_stencil: Some(depth_stencil),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(alpha_target())],
        }),
        multiview_mask: None,
        cache: None,
    })
}
