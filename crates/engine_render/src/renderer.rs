//! GPU 렌더러: 렌더 그래프(`graph`)가 정한 순서로 3D(그림자 → PBR → 톤매핑)와 2D(스프라이트·디버그 선)를
//! 메인 텍스처에 그리고, 창 서피스로 복사한다.

use std::collections::HashMap;
use std::io::BufWriter;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use engine_window::PrimaryWindow;

use engine_asset::{AssetId, Assets, Filter, Image};

use engine_graphics::{PassReport, RenderGraphReport};

use crate::extract::ExtractedFrame;
use crate::graph::{Pass, schedule};
use crate::render3d::{Renderer3d, frame_uniform};
use crate::shaders;

/// UI 그리기 입력 (`ui` 기능이면 egui 결과, 아니면 빈 타입).
#[cfg(feature = "ui")]
pub(crate) type UiInput = engine_ui::UiFrame;
/// UI 그리기 입력 (`ui` 기능이면 egui 결과, 아니면 빈 타입).
#[cfg(not(feature = "ui"))]
pub(crate) struct UiInput;

/// 이번 프레임의 UI 두 벌. 개발 도구(`tools`)는 화면에만, 게임 UI(`game`)는 메인 텍스처에 그려 스크린숏에 찍힌다.
/// egui 컨텍스트가 따로라 텍스처 번호가 겹치므로 egui 렌더러도 따로 둔다.
#[derive(Default)]
pub(crate) struct UiFrames {
    /// 개발 도구 (`engine_ui::UiFrame`).
    pub tools: Option<UiInput>,
    /// 게임 UI (`engine_ui::GameUiFrame`).
    pub game: Option<UiInput>,
}

/// 게임 화면 텍스처 형식. sRGB라 셰이더는 선형으로 계산하고 저장 시 감마가 적용된다. PNG로 그대로 읽어낼 수 있다.
const MAIN_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
/// 스프라이트 인스턴스 하나의 f32 개수 (`center` 2, `size` 2, `axis` 2, `anchor` 2, `color` 4, `uv_min` 2, `uv_max` 2).
const INSTANCE_FLOATS: usize = 16;
/// 선 정점 하나의 f32 개수 (위치 2, 색 4).
const LINE_FLOATS: usize = 6;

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

/// 그릴 곳.
enum Target {
    /// 창.
    Surface {
        surface: wgpu::Surface<'static>,
        config: wgpu::SurfaceConfiguration,
        blit: Blit,
    },
    /// 창 없이 메인 텍스처만 (헤드리스 `--offscreen`).
    Offscreen,
}

struct Blit {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    bind_group: Option<wgpu::BindGroup>,
}

struct MainTexture {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    width: u32,
    height: u32,
}

struct GpuTexture {
    bind_group: wgpu::BindGroup,
    width: u32,
    height: u32,
}

/// GPU 시간 측정 (타임스탬프 쿼리). 결과는 몇 프레임 늦게 도착한다 — 기다리지 않는다.
struct GpuTimer {
    queries: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    readbacks: Vec<(wgpu::Buffer, Arc<AtomicU8>)>,
    period_ns: f32,
    latest_ns: Option<u64>,
}

/// 읽기 버퍼 상태: 비어 있음 → 복사 기록됨 → 매핑 중 → 읽을 수 있음 → 비어 있음.
const FREE: u8 = 0;
const RESOLVED: u8 = 1;
const READY: u8 = 2;
const MAPPING: u8 = 3;

/// 렌더러 리소스. `wgpu` 타입은 이 크레이트 밖으로 나가지 않는다 (RHI 경계).
pub(crate) struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    target: Target,
    main: MainTexture,
    camera: wgpu::Buffer,
    camera_group: wgpu::BindGroup,
    sprite_pipeline: wgpu::RenderPipeline,
    texture_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    white: GpuTexture,
    /// 이미지 번호 → (GPU 텍스처, 올린 버전). 버전이 바뀌면(핫 리로드) 다시 올린다.
    textures: HashMap<u64, (GpuTexture, u32)>,
    linear_sampler: wgpu::Sampler,
    instances: wgpu::Buffer,
    line_pipeline: wgpu::RenderPipeline,
    lines: wgpu::Buffer,
    timer: Option<GpuTimer>,
    instance_data: Vec<f32>,
    line_data: Vec<f32>,
    batches: Vec<(u64, u32, u32)>,
    /// 이번 프레임에 화면 표시를 기다린 시간 (수직 동기화, ns).
    present_wait_ns: u64,
    /// egui 렌더러 (`ui` 기능). 첫 UI 프레임에 만든다.
    #[cfg(feature = "ui")]
    ui: Option<egui_wgpu::Renderer>,
    /// 게임 UI용 egui 렌더러 (메인 텍스처 형식).
    #[cfg(feature = "ui")]
    game_ui: Option<egui_wgpu::Renderer>,
    /// 3D 패스 (M9)
    three: Renderer3d,
    /// 마지막 프레임의 렌더 그래프 (`render.graph`)
    pub report: RenderGraphReport,
    /// 어댑터 이름·백엔드 (진단용).
    pub adapter: String,
}

/// 렌더러를 만들 때 고르는 대상.
pub(crate) enum TargetKind {
    Window(PrimaryWindow, u32, u32),
    Offscreen(u32, u32),
}

impl Renderer {
    pub(crate) async fn new(kind: TargetKind) -> Result<Self, RenderError> {
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let surface = match &kind {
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
        let info = adapter.get_info();
        let adapter_name = format!("{} ({:?})", info.name, info.backend);
        let timestamps = adapter.features().contains(wgpu::Features::TIMESTAMP_QUERY);
        tracing::info!(
            adapter = %info.name,
            backend = ?info.backend,
            device_type = ?info.device_type,
            gpu_timing = timestamps,
            "GPU 어댑터 선택"
        );
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("engine device"),
                required_features: if timestamps {
                    wgpu::Features::TIMESTAMP_QUERY
                } else {
                    wgpu::Features::empty()
                },
                ..Default::default()
            })
            .await?;

        let (target, width, height) = make_target(kind, surface, &adapter, &device)?;

        let (camera, camera_layout, camera_group) = camera_resources(&device);
        let texture_layout = texture_layout(&device, "sprite texture layout");
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("sprite sampler"),
            // 픽셀 아트가 뭉개지지 않도록 가장 가까운 텍셀 (M4에서 텍스처별 설정).
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let sprite_pipeline = sprite_pipeline(&device, &camera_layout, &texture_layout);
        let line_pipeline = line_pipeline(&device, &camera_layout);
        let white = upload_texture(
            &device,
            &queue,
            &texture_layout,
            &sampler,
            (1, 1),
            true,
            &[255; 4],
        );
        let linear_sampler = device_linear_sampler(&device);
        let main = MainTexture::new(&device, width, height);
        let timer = timestamps.then(|| GpuTimer::new(&device, &queue));
        let three = Renderer3d::new(&device, &texture_layout);

        let mut renderer = Self {
            instances: buffer(
                &device,
                "sprite instances",
                1024,
                wgpu::BufferUsages::VERTEX,
            ),
            lines: buffer(&device, "debug lines", 1024, wgpu::BufferUsages::VERTEX),
            device,
            queue,
            target,
            main,
            camera,
            camera_group,
            sprite_pipeline,
            texture_layout,
            sampler,
            white,
            textures: HashMap::new(),
            linear_sampler,
            line_pipeline,
            timer,
            instance_data: Vec::new(),
            line_data: Vec::new(),
            batches: Vec::new(),
            present_wait_ns: 0,
            #[cfg(feature = "ui")]
            ui: None,
            #[cfg(feature = "ui")]
            game_ui: None,
            three,
            report: RenderGraphReport::default(),
            adapter: adapter_name,
        };
        renderer.rebind_blit();
        Ok(renderer)
    }

    /// 창 크기가 바뀌면 서피스와 메인 텍스처를 다시 만든다. 0 크기(최소화)는 건너뛴다.
    pub(crate) fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        if let Target::Surface {
            surface, config, ..
        } = &mut self.target
        {
            if config.width == width && config.height == height {
                return;
            }
            config.width = width;
            config.height = height;
            surface.configure(&self.device, config);
        } else {
            return;
        }
        self.main = MainTexture::new(&self.device, width, height);
        self.rebind_blit();
        tracing::debug!(width, height, "렌더 대상 크기 변경");
    }

    fn rebind_blit(&mut self) {
        if let Target::Surface { blit, .. } = &mut self.target {
            blit.bind_group = Some(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("blit source"),
                layout: &blit.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&self.main.view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                ],
            }));
        }
    }

    /// 화면 크기 (픽셀).
    pub(crate) fn size(&self) -> (u32, u32) {
        (self.main.width, self.main.height)
    }

    /// 이번 프레임에 수직 동기화로 기다린 시간 (ns). CPU 시간에서 빼야 실제 작업 시간이다.
    pub(crate) fn present_wait_ns(&self) -> u64 {
        self.present_wait_ns
    }

    /// 최근 측정된 GPU 시간 (ns).
    pub(crate) fn gpu_ns(&self) -> Option<u64> {
        self.timer.as_ref().and_then(|t| t.latest_ns)
    }

    /// 이미지 번호의 GPU 텍스처. 처음 보거나 버전이 바뀌었으면 올린다. 없으면 `None`.
    fn texture_for(&mut self, key: u64, images: &Assets<Image>) -> Option<&GpuTexture> {
        if key == 0 {
            return Some(&self.white);
        }
        let image = images.get(AssetId(key))?;
        let stale = self
            .textures
            .get(&key)
            .is_none_or(|(_, v)| *v != image.version);
        if stale {
            let sampler = match image.settings.filter {
                Filter::Nearest => &self.sampler,
                Filter::Linear => &self.linear_sampler,
            };
            let texture = upload_texture(
                &self.device,
                &self.queue,
                &self.texture_layout,
                sampler,
                (image.width, image.height),
                image.settings.srgb,
                &image.rgba,
            );
            self.textures.insert(key, (texture, image.version));
        }
        self.textures.get(&key).map(|(t, _)| t)
    }

    /// 장면 준비: 2D 카메라·인스턴스·선, 3D 그리기 목록과 그 텍스처. 3D 물체 수를 돌려준다.
    fn prepare_scene(
        &mut self,
        frame: &ExtractedFrame,
        images: &Assets<Image>,
        models: &Assets<engine_graphics::GltfModel>,
    ) -> u32 {
        let (width, height) = self.size();
        let zoom = frame.zoom;
        #[expect(clippy::cast_precision_loss, reason = "화면 크기(픽셀)는 f32로 정확")]
        let scale = [
            2.0 * zoom / width as f32,
            2.0 * zoom / height as f32,
            0.0,
            0.0,
        ];
        self.queue
            .write_buffer(&self.camera, 0, bytemuck::cast_slice(&scale));

        self.build_instances(frame, images);
        self.build_lines(frame);
        #[expect(clippy::cast_precision_loss, reason = "화면 크기(픽셀)는 f32로 정확")]
        let aspect = width as f32 / height.max(1) as f32;
        let uniform = frame_uniform(&frame.three, aspect);
        let objects = self.three.prepare(
            &self.device,
            &self.queue,
            &frame.three,
            models,
            &uniform,
            (width, height),
        );
        let keys: Vec<u64> = self
            .three
            .draws
            .iter()
            .flat_map(|d| [d.base_texture, d.mr_texture])
            .collect();
        for key in keys {
            let _ = self.texture_for(key, images);
        }
        objects
    }

    /// 한 프레임을 그린다. `screenshot`이 있으면 메인 텍스처를 PNG로 저장한다.
    /// UI는 보통 찍히지 않는다 (창 서피스에만 그림). 오프스크린에서 `(경로, true)`면 UI를 메인 텍스처 위에 그린 뒤 찍는다.
    pub(crate) fn render(
        &mut self,
        frame: &ExtractedFrame,
        images: &Assets<Image>,
        models: &Assets<engine_graphics::GltfModel>,
        screenshot: Option<(&Path, bool)>,
        ui: &mut UiFrames,
    ) {
        let mut game = ui.game.as_mut();
        let mut ui = ui.tools.as_mut();
        let ui_shot = matches!(self.target, Target::Offscreen)
            && screenshot.is_some_and(|(_, u)| u)
            && ui.is_some();
        let screenshot = screenshot.map(|(path, _)| path);
        self.timer_poll();
        let objects = self.prepare_scene(frame, images, models);

        let has_blit = matches!(self.target, Target::Surface { .. });
        let game_draws = game_ui_draws(game.as_deref());
        let passes = self.declare_passes(
            objects,
            game_draws,
            screenshot.is_some() && !ui_shot,
            has_blit,
        );
        let outputs: &[&str] = if has_blit {
            &["surface", "readback"]
        } else {
            &["main", "readback"]
        };
        let plan = schedule(&passes, &[], outputs);
        let c = frame.clear;
        let clear = wgpu::Color {
            r: f64::from(c.r),
            g: f64::from(c.g),
            b: f64::from(c.b),
            a: 1.0,
        };

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame"),
            });
        let mut extra = self.prepare_game_ui(&mut encoder, game.as_deref_mut());
        let mut readback = self.run_passes(
            &mut encoder,
            &passes,
            &plan,
            clear,
            has_blit,
            game.as_deref(),
        );
        self.finish_game_ui(game);
        self.report = self.graph_report(&passes, &plan);
        if ui_shot && let Some(ui) = ui.take() {
            // 오프스크린 UI 스크린숏: 메인 텍스처 위에 UI → 복사 (그래프 밖의 한 번짜리 단계)
            let (w, h) = (self.main.width, self.main.height);
            let texture = self.main.texture.clone();
            extra.extend(self.paint_ui(&mut encoder, &texture, MAIN_FORMAT, (w, h), ui));
            readback = Some(self.copy_main(&mut encoder));
        }

        let acquire = std::time::Instant::now();
        let surface_frame = if plan.order.iter().any(|i| passes[*i].name == "present") {
            self.blit_to_surface(&mut encoder)
        } else {
            None
        };
        let mut waited = acquire.elapsed();
        if let (Some(target), Some(ui), Target::Surface { config, .. }) =
            (&surface_frame, ui, &self.target)
        {
            let (format, size) = (config.format, (config.width, config.height));
            extra.extend(self.paint_ui(&mut encoder, &target.texture, format, size, ui));
        }
        self.timer_resolve(&mut encoder);
        self.queue
            .submit(extra.into_iter().chain([encoder.finish()]));
        self.timer_after_submit();
        if let Some(frame) = surface_frame {
            let present = std::time::Instant::now();
            self.queue.present(frame);
            waited += present.elapsed();
        }
        self.present_wait_ns = u64::try_from(waited.as_nanos()).unwrap_or(u64::MAX);
        if let (Some(path), Some((buffer, padded))) = (screenshot, readback) {
            match self.save_readback(&buffer, padded, path) {
                Ok(()) => {
                    let (width, height) = self.size();
                    tracing::info!(path = %path.display(), width, height, "스크린숏 저장");
                }
                Err(error) => tracing::error!(path = %path.display(), %error, "스크린숏 저장 실패"),
            }
        }
    }

    fn build_instances(&mut self, frame: &ExtractedFrame, images: &Assets<Image>) {
        self.instance_data.clear();
        self.batches.clear();
        for (index, sprite) in frame.sprites.iter().enumerate() {
            let found = if sprite.missing {
                None
            } else {
                self.texture_for(sprite.image, images)
            };
            let (texture_key, size, color) = match found {
                Some(texture) => {
                    #[expect(clippy::cast_precision_loss, reason = "이미지 크기는 f32로 정확")]
                    let image_size = [texture.width as f32, texture.height as f32];
                    let size = if sprite.size == [0.0, 0.0] {
                        image_size
                    } else {
                        sprite.size
                    };
                    (sprite.image, size, sprite.color)
                }
                None => (
                    0,
                    if sprite.size == [0.0, 0.0] {
                        [32.0, 32.0]
                    } else {
                        sprite.size
                    },
                    [1.0, 0.0, 1.0, 1.0],
                ),
            };
            let size = [size[0] * sprite.scale[0], size[1] * sprite.scale[1]];
            let (u0, u1) = if sprite.flip_x {
                (1.0, 0.0)
            } else {
                (0.0, 1.0)
            };
            self.instance_data.extend_from_slice(&[
                sprite.center[0],
                sprite.center[1],
                size[0],
                size[1],
                sprite.axis[0],
                sprite.axis[1],
                sprite.anchor[0],
                sprite.anchor[1],
                color[0],
                color[1],
                color[2],
                color[3],
                u0,
                0.0,
                u1,
                1.0,
            ]);
            let index = u32::try_from(index).unwrap_or(u32::MAX);
            match self.batches.last_mut() {
                Some((key, _, end)) if *key == texture_key => *end = index + 1,
                _ => self.batches.push((texture_key, index, index + 1)),
            }
        }
        let bytes: &[u8] = bytemuck::cast_slice(&self.instance_data);
        ensure_capacity(
            &self.device,
            &mut self.instances,
            bytes.len(),
            "sprite instances",
            wgpu::BufferUsages::VERTEX,
        );
        self.queue.write_buffer(&self.instances, 0, bytes);
    }

    fn build_lines(&mut self, frame: &ExtractedFrame) {
        self.line_data.clear();
        for (from, to, color) in &frame.lines {
            for point in [from, to] {
                self.line_data.extend_from_slice(&[
                    point[0], point[1], color[0], color[1], color[2], color[3],
                ]);
            }
        }
        let bytes: &[u8] = bytemuck::cast_slice(&self.line_data);
        ensure_capacity(
            &self.device,
            &mut self.lines,
            bytes.len(),
            "debug lines",
            wgpu::BufferUsages::VERTEX,
        );
        self.queue.write_buffer(&self.lines, 0, bytes);
    }

    /// 계획대로 패스를 기록한다. 스크린숏 복사 버퍼를 돌려준다.
    fn run_passes(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        passes: &[Pass],
        plan: &crate::graph::Schedule,
        clear: wgpu::Color,
        has_blit: bool,
        game_ui: Option<&UiInput>,
    ) -> Option<(wgpu::Buffer, u32)> {
        let first_gpu = plan.order.first().copied();
        let stamp = |index: usize, end: bool| {
            self.timer.as_ref().and_then(|t| {
                let begin = first_gpu == Some(index);
                (begin || end).then_some(wgpu::RenderPassTimestampWrites {
                    query_set: &t.queries,
                    beginning_of_pass_write_index: begin.then_some(0),
                    end_of_pass_write_index: end.then_some(1),
                })
            })
        };
        let mut readback = None;
        for &index in &plan.order {
            match passes[index].name {
                "shadow" => self.three.draw_shadow(encoder, stamp(index, false)),
                "opaque3d" => {
                    let white = &self.white.bind_group;
                    let textures = &self.textures;
                    self.three.draw_opaque(encoder, stamp(index, false), |key| {
                        textures.get(&key).map_or(white, |(t, _)| &t.bind_group)
                    });
                }
                "tonemap" => self.three.draw_tonemap(
                    encoder,
                    &self.main.view,
                    plan.clears(index, "main").then_some(clear),
                    stamp(index, false),
                ),
                "debug3d" => self
                    .three
                    .draw_lines(encoder, &self.main.view, stamp(index, false)),
                "main2d" => self.draw_main(
                    encoder,
                    plan.clears(index, "main").then_some(clear),
                    stamp(index, !has_blit),
                ),
                "ui_game" => self.draw_game_ui(encoder, game_ui),
                "screenshot" => readback = Some(self.copy_main(encoder)),
                _ => {}
            }
        }
        readback
    }

    /// 이번 프레임의 패스 선언 (렌더 그래프 입력).
    fn declare_passes(
        &self,
        objects: u32,
        game_ui: u32,
        screenshot: bool,
        has_blit: bool,
    ) -> Vec<Pass> {
        let shadows = self.three.shadows && objects > 0;
        let mut opaque = Pass::new("opaque3d")
            .writes(&["hdr", "depth"])
            .draws(objects)
            .optional();
        if shadows {
            opaque = opaque.reads(&["shadow_map"]);
        }
        let draws_2d = u32::try_from(self.batches.len()).unwrap_or(u32::MAX)
            + u32::from(!self.line_data.is_empty());
        vec![
            Pass::new("shadow")
                .writes(&["shadow_map"])
                .draws(if shadows { objects } else { 0 })
                .optional(),
            opaque,
            Pass::new("tonemap")
                .reads(&["hdr"])
                .writes(&["main"])
                .draws(1),
            Pass::new("debug3d")
                .reads(&["main", "depth"])
                .writes(&["main"])
                .draws(if objects > 0 {
                    self.three.line_vertices / 2
                } else {
                    0
                })
                .optional(),
            Pass::new("main2d").writes(&["main"]).draws(draws_2d),
            // 게임 UI (M16): 장면 위, 스크린숏·화면 복사 전 → 스크린숏에 찍힌다
            Pass::new("ui_game")
                .reads(&["main"])
                .writes(&["main"])
                .draws(game_ui)
                .optional(),
            Pass::new("screenshot")
                .reads(&["main"])
                .writes(&["readback"])
                .draws(u32::from(screenshot))
                .optional(),
            Pass::new("present")
                .reads(&["main"])
                .writes(&["surface"])
                .draws(u32::from(has_blit))
                .optional(),
        ]
    }

    /// `render.graph`용 보고.
    fn graph_report(&self, passes: &[Pass], plan: &crate::graph::Schedule) -> RenderGraphReport {
        RenderGraphReport {
            frame: 0,
            passes: plan
                .order
                .iter()
                .map(|i| PassReport {
                    name: passes[*i].name.to_owned(),
                    reads: passes[*i].reads.iter().map(|r| (*r).to_owned()).collect(),
                    writes: passes[*i].writes.iter().map(|w| (*w).to_owned()).collect(),
                    draws: passes[*i].draws,
                })
                .collect(),
            culled: plan
                .culled
                .iter()
                .map(|(i, why)| (passes[*i].name.to_owned(), why.clone()))
                .collect(),
            resources: self.describe_resources(),
        }
    }

    /// 자원 설명 (`render.graph`).
    fn describe_resources(&self) -> Vec<(String, String)> {
        let (w, h) = self.size();
        let mut out = vec![("main".to_owned(), format!("Rgba8UnormSrgb {w}×{h}"))];
        out.extend(self.three.describe());
        out
    }

    /// 2D: 스프라이트·디버그 선 → 메인 텍스처 (3D가 없으면 지우고 시작, 있으면 톤매핑 결과 위에).
    fn draw_main(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        clear: Option<wgpu::Color>,
        timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("main2d pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &self.main.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: clear.map_or(wgpu::LoadOp::Load, wgpu::LoadOp::Clear),
                    store: wgpu::StoreOp::Store,
                },
            })],
            timestamp_writes: timestamps,
            ..Default::default()
        });
        if !self.batches.is_empty() {
            pass.set_pipeline(&self.sprite_pipeline);
            pass.set_bind_group(0, &self.camera_group, &[]);
            pass.set_vertex_buffer(0, self.instances.slice(..));
            for &(key, start, end) in &self.batches {
                let texture = if key == 0 {
                    Some(&self.white)
                } else {
                    self.textures.get(&key).map(|(t, _)| t)
                };
                pass.set_bind_group(1, &texture.unwrap_or(&self.white).bind_group, &[]);
                pass.draw(0..6, start..end);
            }
        }
        if !self.line_data.is_empty() {
            let vertices = u32::try_from(self.line_data.len() / LINE_FLOATS).unwrap_or(0);
            pass.set_pipeline(&self.line_pipeline);
            pass.set_bind_group(0, &self.camera_group, &[]);
            pass.set_vertex_buffer(0, self.lines.slice(..));
            pass.draw(0..vertices, 0..1);
        }
    }

    fn blit_to_surface(&self, encoder: &mut wgpu::CommandEncoder) -> Option<wgpu::SurfaceTexture> {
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
            // 창이 가려졌거나(최소화) 시간 초과: 이번 프레임은 화면에 내보내지 않는다.
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                return None;
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                surface.configure(&self.device, config);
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
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("blit to surface"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            timestamp_writes: self
                .timer
                .as_ref()
                .map(|t| wgpu::RenderPassTimestampWrites {
                    query_set: &t.queries,
                    beginning_of_pass_write_index: None,
                    end_of_pass_write_index: Some(1),
                }),
            ..Default::default()
        });
        if let Some(group) = &blit.bind_group {
            pass.set_pipeline(&blit.pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..3, 0..1);
        }
        drop(pass);
        Some(frame)
    }

    /// UI(egui)를 `target` 위에 그린다 (창 서피스, 또는 오프스크린의 메인 텍스처). egui 콜백이 만든 명령 버퍼를 돌려준다 (먼저 제출해야 함).
    /// egui는 감마 공간 색을 내므로 sRGB 텍스처도 sRGB가 아닌 뷰로 그린다 (텍스처의 `view_formats`에 있어야 함).
    #[cfg(feature = "ui")]
    fn paint_ui(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        surface: &wgpu::Texture,
        format: wgpu::TextureFormat,
        (width, height): (u32, u32),
        ui: &mut UiInput,
    ) -> Vec<wgpu::CommandBuffer> {
        let format = format.remove_srgb_suffix();
        let screen = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [width, height],
            pixels_per_point: ui.pixels_per_point.max(0.1),
        };
        let device = &self.device;
        let queue = &self.queue;
        let renderer = self.ui.get_or_insert_with(|| {
            egui_wgpu::Renderer::new(device, format, egui_wgpu::RendererOptions::default())
        });
        let mut delta = std::mem::take(&mut ui.textures_delta);
        for (id, images) in &delta.set {
            for image in images {
                renderer.update_texture(device, queue, *id, image);
            }
        }
        let extra = renderer.update_buffers(device, queue, encoder, &ui.primitives, &screen);
        let view = surface.create_view(&wgpu::TextureViewDescriptor {
            format: Some(format),
            ..Default::default()
        });
        {
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ui"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            renderer.render(&mut pass.forget_lifetime(), &ui.primitives, &screen);
        }
        for id in &delta.free {
            renderer.free_texture(id);
        }
        // egui 규칙: 적용한 변경 목록은 clear 후 버린다 (적용 안 된 채 버리면 패닉).
        delta.clear();
        ui.primitives.clear();
        extra
    }

    /// 게임 UI 텍스처·버퍼를 올린다 (그리기는 렌더 그래프의 `ui_game` 패스에서).
    #[cfg(feature = "ui")]
    fn prepare_game_ui(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        game: Option<&mut UiInput>,
    ) -> Vec<wgpu::CommandBuffer> {
        let Some(game) = game else {
            return Vec::new();
        };
        let screen = self.game_screen(game);
        let device = &self.device;
        let queue = &self.queue;
        let renderer = self.game_ui.get_or_insert_with(|| {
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

    #[cfg(feature = "ui")]
    fn game_screen(&self, game: &UiInput) -> egui_wgpu::ScreenDescriptor {
        egui_wgpu::ScreenDescriptor {
            size_in_pixels: [self.main.width, self.main.height],
            pixels_per_point: game.pixels_per_point.max(0.1),
        }
    }

    /// `ui_game` 패스: 메인 텍스처의 sRGB가 아닌 뷰에 게임 UI를 그린다 (egui는 감마 공간 색을 낸다).
    #[cfg(feature = "ui")]
    fn draw_game_ui(&self, encoder: &mut wgpu::CommandEncoder, game: Option<&UiInput>) {
        let (Some(game), Some(renderer)) = (game, &self.game_ui) else {
            return;
        };
        let view = self.main.texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(MAIN_FORMAT.remove_srgb_suffix()),
            ..Default::default()
        });
        let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("ui_game pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        renderer.render(
            &mut pass.forget_lifetime(),
            &game.primitives,
            &self.game_screen(game),
        );
    }

    /// 그린 뒤 정리: 지울 텍스처를 지우고 변경 목록을 비운다 (egui 규칙: 적용한 변경은 clear 후 버린다).
    #[cfg(feature = "ui")]
    fn finish_game_ui(&mut self, game: Option<&mut UiInput>) {
        let Some(game) = game else {
            return;
        };
        let mut delta = std::mem::take(&mut game.textures_delta);
        if let Some(renderer) = self.game_ui.as_mut() {
            for id in &delta.free {
                renderer.free_texture(id);
            }
        }
        delta.clear();
        game.primitives.clear();
    }

    #[cfg(not(feature = "ui"))]
    #[expect(clippy::unused_self, reason = "ui 기능이 있는 빌드와 같은 시그니처")]
    fn prepare_game_ui(
        &mut self,
        _encoder: &mut wgpu::CommandEncoder,
        _game: Option<&mut UiInput>,
    ) -> Vec<wgpu::CommandBuffer> {
        Vec::new()
    }

    #[cfg(not(feature = "ui"))]
    #[expect(clippy::unused_self, reason = "ui 기능이 있는 빌드와 같은 시그니처")]
    fn draw_game_ui(&self, _encoder: &mut wgpu::CommandEncoder, _game: Option<&UiInput>) {}

    #[cfg(not(feature = "ui"))]
    #[expect(clippy::unused_self, reason = "ui 기능이 있는 빌드와 같은 시그니처")]
    fn finish_game_ui(&mut self, _game: Option<&mut UiInput>) {}

    #[cfg(not(feature = "ui"))]
    #[expect(clippy::unused_self, reason = "ui 기능이 있는 빌드와 같은 시그니처")]
    fn paint_ui(
        &mut self,
        _encoder: &mut wgpu::CommandEncoder,
        _surface: &wgpu::Texture,
        _format: wgpu::TextureFormat,
        _size: (u32, u32),
        _ui: &mut UiInput,
    ) -> Vec<wgpu::CommandBuffer> {
        Vec::new()
    }

    /// 메인 텍스처를 읽기용 버퍼로 복사한다. 행 길이는 256바이트 배수여야 한다 (GPU 복사 규칙).
    fn copy_main(&self, encoder: &mut wgpu::CommandEncoder) -> (wgpu::Buffer, u32) {
        let unpadded = self.main.width * 4;
        let padded = unpadded.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
            * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("screenshot readback"),
            size: u64::from(padded) * u64::from(self.main.height),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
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

    fn save_readback(&self, buffer: &wgpu::Buffer, padded: u32, path: &Path) -> Result<(), String> {
        let (tx, rx) = std::sync::mpsc::channel();
        buffer.map_async(wgpu::MapMode::Read, .., move |result| {
            let _ = tx.send(result);
        });
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| e.to_string())?;
        rx.recv()
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
        let (width, height) = self.size();
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        {
            let data = buffer.get_mapped_range(..).map_err(|e| e.to_string())?;
            for row in data.chunks(padded as usize).take(height as usize) {
                pixels.extend_from_slice(&row[..(width * 4) as usize]);
            }
        }
        buffer.unmap();
        let file = engine_platform::fs::create_output_file(path).map_err(|e| e.to_string())?;
        let mut encoder = png::Encoder::new(BufWriter::new(file), width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .and_then(|mut writer| writer.write_image_data(&pixels))
            .map_err(|e| e.to_string())
    }

    fn timer_poll(&mut self) {
        let Some(timer) = &mut self.timer else {
            return;
        };
        let _ = self.device.poll(wgpu::PollType::Poll);
        for (buffer, state) in &timer.readbacks {
            if state.load(Ordering::Acquire) != READY {
                continue;
            }
            let ticks: [u64; 2] = {
                let Ok(data) = buffer.get_mapped_range(..) else {
                    buffer.unmap();
                    state.store(FREE, Ordering::Release);
                    continue;
                };
                let mut out = [0u64; 2];
                for (slot, chunk) in out.iter_mut().zip(data.as_chunks::<8>().0) {
                    *slot = u64::from_le_bytes(*chunk);
                }
                out
            };
            buffer.unmap();
            state.store(FREE, Ordering::Release);
            if ticks[1] > ticks[0] {
                #[expect(
                    clippy::cast_precision_loss,
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "GPU 틱 → ns 환산 (표시용)"
                )]
                let ns = ((ticks[1] - ticks[0]) as f64 * f64::from(timer.period_ns)) as u64;
                timer.latest_ns = Some(ns);
            }
        }
    }

    fn timer_resolve(&self, encoder: &mut wgpu::CommandEncoder) {
        let Some(timer) = &self.timer else {
            return;
        };
        let Some((buffer, state)) = timer
            .readbacks
            .iter()
            .find(|(_, s)| s.load(Ordering::Acquire) == FREE)
        else {
            return; // 읽기 버퍼가 모두 대기 중이면 이번 프레임은 재지 않는다.
        };
        encoder.resolve_query_set(&timer.queries, 0..2, &timer.resolve, 0);
        encoder.copy_buffer_to_buffer(&timer.resolve, 0, buffer, 0, 16);
        state.store(RESOLVED, Ordering::Release);
    }

    fn timer_after_submit(&self) {
        let Some(timer) = &self.timer else {
            return;
        };
        for (buffer, state) in &timer.readbacks {
            if state
                .compare_exchange(RESOLVED, MAPPING, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                let state = Arc::clone(state);
                buffer.map_async(wgpu::MapMode::Read, .., move |result| {
                    state.store(if result.is_ok() { READY } else { FREE }, Ordering::Release);
                });
            }
        }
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
            // 오프스크린 UI 스크린숏: egui는 sRGB가 아닌 뷰에 그린다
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
        let layout = texture_layout(device, "blit layout");
        let module = shader(device, "blit", shaders::BLIT);
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("blit"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("blit"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Self {
            pipeline,
            layout,
            bind_group: None,
        }
    }
}

impl GpuTimer {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let readbacks = (0..3)
            .map(|_| {
                (
                    buffer(
                        device,
                        "gpu timer readback",
                        16,
                        wgpu::BufferUsages::MAP_READ,
                    ),
                    Arc::new(AtomicU8::new(FREE)),
                )
            })
            .collect();
        Self {
            queries: device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("gpu timer"),
                ty: wgpu::QueryType::Timestamp,
                count: 2,
            }),
            resolve: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("gpu timer resolve"),
                size: 16,
                usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            }),
            readbacks,
            period_ns: queue.get_timestamp_period(),
            latest_ns: None,
        }
    }
}

/// 렌더 대상을 만든다: 창이면 서피스 구성 + 복사 파이프라인, 아니면 오프스크린.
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
            // 백엔드마다 기본 표시 모드가 달라(M0: Vulkan=Fifo, DX12=Mailbox) 수직 동기화로 고정한다.
            config.present_mode = wgpu::PresentMode::AutoVsync;
            // UI(egui)는 감마 공간 출력을 기대하므로 sRGB가 아닌 보기도 만들 수 있게 한다.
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

/// 카메라 배율 유니폼 (16바이트)과 그 바인드 그룹.
fn camera_resources(
    device: &wgpu::Device,
) -> (wgpu::Buffer, wgpu::BindGroupLayout, wgpu::BindGroup) {
    let camera = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("camera"),
        size: 16,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let camera_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("camera layout"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }],
    });
    let camera_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("camera"),
        layout: &camera_layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: camera.as_entire_binding(),
        }],
    });
    (camera, camera_layout, camera_group)
}

fn shader(device: &wgpu::Device, label: &str, source: &str) -> wgpu::ShaderModule {
    device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    })
}

fn buffer(
    device: &wgpu::Device,
    label: &str,
    size: u64,
    usage: wgpu::BufferUsages,
) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size,
        usage: usage | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// 버퍼가 작으면 2배씩 키운다 (프레임마다 다시 만들지 않도록).
fn ensure_capacity(
    device: &wgpu::Device,
    buf: &mut wgpu::Buffer,
    needed: usize,
    label: &str,
    usage: wgpu::BufferUsages,
) {
    let needed = needed as u64;
    if buf.size() >= needed {
        return;
    }
    let size = needed.next_power_of_two().max(1024);
    *buf = buffer(device, label, size, usage);
}

fn texture_layout(device: &wgpu::Device, label: &str) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(label),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ],
    })
}

pub(crate) fn alpha_target() -> [Option<wgpu::ColorTargetState>; 1] {
    [Some(wgpu::ColorTargetState {
        format: MAIN_FORMAT,
        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
        write_mask: wgpu::ColorWrites::ALL,
    })]
}

fn sprite_pipeline(
    device: &wgpu::Device,
    camera: &wgpu::BindGroupLayout,
    texture: &wgpu::BindGroupLayout,
) -> wgpu::RenderPipeline {
    let module = shader(device, "sprite", shaders::SPRITE);
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("sprite"),
        bind_group_layouts: &[Some(camera), Some(texture)],
        immediate_size: 0,
    });
    let attributes = wgpu::vertex_attr_array![
        0 => Float32x2, 1 => Float32x2, 2 => Float32x2, 3 => Float32x2,
        4 => Float32x4, 5 => Float32x2, 6 => Float32x2
    ];
    let targets = alpha_target();
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("sprite"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: (INSTANCE_FLOATS * 4) as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &attributes,
            })],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &targets,
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn line_pipeline(device: &wgpu::Device, camera: &wgpu::BindGroupLayout) -> wgpu::RenderPipeline {
    let module = shader(device, "lines", shaders::LINES);
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("lines"),
        bind_group_layouts: &[Some(camera)],
        immediate_size: 0,
    });
    let attributes = wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x4];
    let targets = alpha_target();
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("lines"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: (LINE_FLOATS * 4) as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &attributes,
            })],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::LineList,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &targets,
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn upload_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    (width, height): (u32, u32),
    srgb: bool,
    rgba: &[u8],
) -> GpuTexture {
    let size = wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("sprite image"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        // sRGB 그림은 샘플링할 때 선형으로 바뀐다. 데이터 텍스처(.meta srgb: false)는 그대로.
        format: if srgb {
            wgpu::TextureFormat::Rgba8UnormSrgb
        } else {
            wgpu::TextureFormat::Rgba8Unorm
        },
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width * 4),
            rows_per_image: Some(height),
        },
        size,
    );
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("sprite image"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    });
    GpuTexture {
        bind_group,
        width,
        height,
    }
}

fn device_linear_sampler(device: &wgpu::Device) -> wgpu::Sampler {
    device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("linear sampler"),
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    })
}

/// 게임 UI 그리기 수 (`render.graph`의 `ui_game` 패스).
#[cfg(feature = "ui")]
fn game_ui_draws(game: Option<&UiInput>) -> u32 {
    game.map_or(0, |g| u32::try_from(g.primitives.len()).unwrap_or(u32::MAX))
}

#[cfg(not(feature = "ui"))]
fn game_ui_draws(_game: Option<&UiInput>) -> u32 {
    0
}
