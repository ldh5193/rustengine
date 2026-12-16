//! 출력 대상: 게임 화면 텍스처(메인)와 그것을 내보내는 곳 (창 서피스 또는 화면 없음), 스크린숏 읽기.

use std::io::BufWriter;
use std::path::Path;
use std::sync::Arc;

use engine_graphics::GpuAdapter as AdapterReport;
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
    #[error("`--gpu {0}`에 맞는 GPU 어댑터가 없음 (있는 것: {1})")]
    NoMatch(String, String),
    #[error(
        "엔진이 쓰는 기능을 갖춘 GPU 어댑터가 없음 (있는 것: {0}). `--gpu`로 직접 고르면 기능이 부족한 것도 시도한다"
    )]
    Unsupported(String),
    #[error("쓸 수 있는 GPU 어댑터가 없음: {0}")]
    AllFailed(String),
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
    /// 고른 어댑터
    pub report: AdapterReport,
    /// 조건에 맞은 어댑터 전부 (시도 순서)
    pub available: Vec<AdapterReport>,
    /// GPU 시간 측정 가능
    pub timestamps: bool,
}

fn report_of(adapter: &wgpu::Adapter) -> AdapterReport {
    let info = adapter.get_info();
    AdapterReport {
        backend: format!("{:?}", info.backend),
        kind: format!("{:?}", info.device_type),
        driver: format!("{} {}", info.driver, info.driver_info)
            .trim()
            .to_owned(),
        full: is_full(adapter),
        software: info.device_type == wgpu::DeviceType::Cpu,
        max_texture: adapter.limits().max_texture_dimension_2d,
        name: info.name,
    }
}

/// `--gpu` 값에 맞는지: 백엔드 이름, `software`, 또는 어댑터 이름의 일부 (대소문자 무시).
fn matches(report: &AdapterReport, want: &str) -> bool {
    let want = want.to_ascii_lowercase();
    let backend = report.backend.to_ascii_lowercase();
    match want.as_str() {
        "software" | "cpu" => report.software,
        "dx12" | "d3d12" => backend == "dx12",
        "gl" | "opengl" | "gles" => backend == "gl",
        "vulkan" | "metal" => backend == want,
        _ => report.name.to_ascii_lowercase().contains(&want),
    }
}

/// 먼저 시도할 순서: 기능을 다 갖춘 것, 그 안에서 외장·내장·가상·기타·소프트웨어.
fn order(report: &AdapterReport) -> (bool, u8) {
    let kind = match report.kind.as_str() {
        "DiscreteGpu" => 0,
        "IntegratedGpu" => 1,
        "VirtualGpu" => 2,
        "Cpu" => 4,
        _ => 3,
    };
    (!report.full, kind)
}

/// 엔진이 쓰는 기능(컴퓨트·큐브 배열 등)과 기본 한도를 모두 갖춘 어댑터인지.
fn is_full(adapter: &wgpu::Adapter) -> bool {
    wgpu::Limits::default().check_limits(&adapter.limits())
        && adapter.get_downlevel_capabilities().is_webgpu_compliant()
}

/// 이 컴퓨터의 GPU 어댑터를 시도 순서대로.
pub(crate) async fn list_adapters() -> Vec<AdapterReport> {
    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let mut reports: Vec<AdapterReport> = instance
        .enumerate_adapters(wgpu::Backends::all())
        .await
        .iter()
        .map(report_of)
        .collect();
    reports.sort_by_key(order);
    reports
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
        let (width, height) = fit(device, width, height);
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

/// 장치가 만들 수 있는 텍스처 크기 안으로 맞춘다 (최소 1).
fn fit(device: &wgpu::Device, width: u32, height: u32) -> (u32, u32) {
    let max = device.limits().max_texture_dimension_2d;
    (width.clamp(1, max), height.clamp(1, max))
}

impl MainTexture {
    fn new(device: &wgpu::Device, width: u32, height: u32) -> Self {
        let (width, height) = fit(device, width, height);
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("main color"),
            size: wgpu::Extent3d {
                width,
                height,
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
            width,
            height,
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

/// 어댑터에서 장치를 연다. 반환: (장치, 큐, GPU 시간 측정 가능).
async fn open(
    adapter: &wgpu::Adapter,
) -> Result<(wgpu::Device, wgpu::Queue, bool), wgpu::RequestDeviceError> {
    let timestamps = adapter.features().contains(TIMER_FEATURES);
    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor {
            label: Some("engine device"),
            required_features: if timestamps {
                TIMER_FEATURES
            } else {
                wgpu::Features::empty()
            },
            required_limits: wgpu::Limits::default().or_worse_values_from(&adapter.limits()),
            ..Default::default()
        })
        .await?;
    Ok((device, queue, timestamps))
}

/// 어댑터 고르기 조건.
#[derive(Debug, Clone, Default)]
pub(crate) struct Selection {
    /// 쓸 GPU (`--gpu`)
    pub want: Option<String>,
    /// 지난 실행이 시작 도중 죽었을 때 쓰던 어댑터 ([`label`]): 맨 뒤로 미룬다
    pub avoid: Option<String>,
    /// 시도하는 어댑터를 적어 둘 파일 (시작 도중 죽으면 다음 실행이 읽는다)
    pub marker: Option<std::path::PathBuf>,
}

/// 어댑터를 가리키는 이름 (`이름 (백엔드)`).
fn label(report: &AdapterReport) -> String {
    format!("{} ({})", report.name, report.backend)
}

/// 시도 순서: 지난번에 죽은 어댑터는 맨 뒤, 그 밖은 [`order`].
fn try_order(report: &AdapterReport, avoid: Option<&str>) -> (bool, (bool, u8)) {
    (avoid == Some(label(report).as_str()), order(report))
}

/// 어댑터를 고르고 장치를 연다: 조건에 맞는 것을 좋은 순서로 시도하고, 실패하면 다음 것으로 넘어간다.
pub(crate) async fn open_device(
    kind: &TargetKind,
    selection: &Selection,
) -> Result<Opened, RenderError> {
    let want = selection.want.as_deref();
    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let surface = match kind {
        TargetKind::Window(window, ..) => Some(instance.create_surface(Arc::clone(&window.0))?),
        TargetKind::Offscreen(..) => None,
    };
    let mut adapters: Vec<(AdapterReport, wgpu::Adapter)> = instance
        .enumerate_adapters(wgpu::Backends::all())
        .await
        .into_iter()
        .filter(|a| surface.as_ref().is_none_or(|s| a.is_surface_supported(s)))
        .map(|a| (report_of(&a), a))
        .collect();
    let listed = !adapters.is_empty();
    if !listed {
        // 어댑터를 나열할 수 없는 환경(웹)은 고르기를 맡긴다.
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: surface.as_ref(),
                ..Default::default()
            })
            .await?;
        adapters.push((report_of(&adapter), adapter));
    }
    let names: Vec<String> = adapters.iter().map(|(r, _)| label(r)).collect();
    if let Some(want) = want {
        adapters.retain(|(r, _)| matches(r, want));
        if adapters.is_empty() {
            return Err(RenderError::NoMatch(want.to_owned(), names.join(", ")));
        }
    } else if listed {
        // 기능이 부족한 어댑터는 화면이 깨지므로 직접 고를 때만 쓴다.
        adapters.retain(|(r, _)| r.full);
        if adapters.is_empty() {
            return Err(RenderError::Unsupported(names.join(", ")));
        }
    }
    adapters.sort_by_key(|(r, _)| try_order(r, selection.avoid.as_deref()));
    if let Some(avoid) = &selection.avoid
        && adapters.len() > 1
    {
        tracing::warn!(
            avoid,
            "지난 실행이 그래픽 시작 도중 끝나서 이번에는 다른 GPU 어댑터부터 시도합니다"
        );
    }
    let available: Vec<AdapterReport> = adapters.iter().map(|(r, _)| r.clone()).collect();
    let mut failures = Vec::new();
    for (report, adapter) in adapters {
        if let Some(marker) = &selection.marker {
            // 적지 못해도 실행에는 지장이 없다.
            let _ = engine_platform::fs::write_output_file(marker, label(&report).as_bytes());
        }
        match open(&adapter).await {
            Ok((device, queue, timestamps)) => {
                announce(&report, timestamps);
                return Ok(Opened {
                    surface,
                    adapter,
                    device,
                    queue,
                    report,
                    available,
                    timestamps,
                });
            }
            Err(error) => {
                tracing::warn!(adapter = %report.name, backend = %report.backend, %error, "이 GPU 어댑터로는 장치를 열지 못해 다음 것을 시도합니다");
                failures.push(format!("{}: {error}", label(&report)));
            }
        }
    }
    Err(RenderError::AllFailed(failures.join("; ")))
}

fn make_target(
    kind: TargetKind,
    surface: Option<wgpu::Surface<'static>>,
    adapter: &wgpu::Adapter,
    device: &wgpu::Device,
) -> Result<(Target, u32, u32), RenderError> {
    let made = match (kind, surface) {
        (TargetKind::Window(_, width, height), Some(surface)) => {
            let (width, height) = fit(device, width, height);
            let mut config = surface
                .get_default_config(adapter, width, height)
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

/// 고른 어댑터를 로그에 남긴다.
fn announce(report: &AdapterReport, timestamps: bool) {
    tracing::info!(
        adapter = %report.name,
        backend = %report.backend,
        device_type = %report.kind,
        driver = %report.driver,
        gpu_timing = timestamps,
        "GPU 어댑터 선택"
    );
    if report.software {
        tracing::warn!(
            "하드웨어 GPU를 쓸 수 없어 소프트웨어(CPU) 렌더링으로 실행합니다. 느릴 수 있습니다 — 그래픽 드라이버를 확인하세요"
        );
    }
    if !report.full {
        tracing::warn!(
            max_texture = report.max_texture,
            "이 GPU는 엔진이 쓰는 기능 일부를 지원하지 않아 화면이 올바르지 않을 수 있습니다"
        );
    }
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

#[cfg(test)]
mod tests {
    use super::{AdapterReport, label, matches, try_order};

    fn adapter(name: &str, backend: &str, kind: &str, full: bool) -> AdapterReport {
        AdapterReport {
            name: name.to_owned(),
            backend: backend.to_owned(),
            kind: kind.to_owned(),
            full,
            software: kind == "Cpu",
            ..AdapterReport::default()
        }
    }

    #[test]
    fn selector_matches_backend_software_or_name_part() {
        let nvidia = adapter("NVIDIA GeForce RTX", "Dx12", "DiscreteGpu", true);
        let warp = adapter("Microsoft Basic Render Driver", "Dx12", "Cpu", true);
        assert!(matches(&nvidia, "DX12") && matches(&nvidia, "geforce"));
        assert!(!matches(&nvidia, "vulkan") && !matches(&nvidia, "software"));
        assert!(matches(&warp, "software"));
    }

    #[test]
    fn tries_capable_hardware_first_and_last_crashed_adapter_last() {
        let mut list = [
            adapter("Soft", "Dx12", "Cpu", true),
            adapter("Old", "Gl", "Other", false),
            adapter("Intel", "Vulkan", "IntegratedGpu", true),
            adapter("Nvidia", "Vulkan", "DiscreteGpu", true),
            adapter("Nvidia", "Dx12", "DiscreteGpu", true),
        ];
        let names = |list: &[AdapterReport]| list.iter().map(label).collect::<Vec<_>>();
        list.sort_by_key(|r| try_order(r, None));
        assert_eq!(
            names(&list),
            [
                "Nvidia (Vulkan)",
                "Nvidia (Dx12)",
                "Intel (Vulkan)",
                "Soft (Dx12)",
                "Old (Gl)"
            ]
        );
        list.sort_by_key(|r| try_order(r, Some("Nvidia (Vulkan)")));
        assert_eq!(names(&list)[0], "Nvidia (Dx12)");
        assert_eq!(names(&list)[4], "Nvidia (Vulkan)");
    }
}
