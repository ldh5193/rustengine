//! GPU 렌더러: 렌더 그래프 순서로 3D와 2D를 메인 텍스처에 그리고 창 서피스로 복사한다.

use std::collections::HashMap;
use std::io::BufWriter;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use engine_window::PrimaryWindow;

use engine_asset::{AssetId, Assets, Filter, Image};

use engine_graphics::{PassReport, RenderGraphReport};

use crate::batches::{self, BatchCache};
use crate::extract::{BatchData, ExtractedFrame, SpriteData};
use crate::graph::{Pass, schedule};
use crate::render3d::{Renderer3d, frame_uniform};
use crate::shaders;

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

/// 게임 화면 텍스처 형식 (sRGB).
pub(crate) const MAIN_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
/// 스프라이트 인스턴스 하나의 f32 개수.
pub(crate) const INSTANCE_FLOATS: usize = 16;
/// 선 정점 하나의 f32 개수.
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

struct MainTexture {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    width: u32,
    height: u32,
}

struct GpuTexture {
    bind_group: wgpu::BindGroup,
    view: wgpu::TextureView,
    width: u32,
    height: u32,
    linear: bool,
}

/// GPU 시간 측정 (타임스탬프 쿼리, 결과는 몇 프레임 늦게 도착한다).
struct GpuTimer {
    queries: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    readbacks: Vec<(wgpu::Buffer, Arc<AtomicU8>)>,
    period_ns: f32,
    latest_ns: Option<u64>,
}

/// 읽기 버퍼 상태: 비어 있음 → 복사 기록됨 → 매핑 중 → 읽을 수 있음.
const FREE: u8 = 0;
const RESOLVED: u8 = 1;
const READY: u8 = 2;
const MAPPING: u8 = 3;

/// 2D 그리기 한 번: 낱개 스프라이트 범위 (텍스처, 시작, 끝) 또는 미리 올린 묶음 (열쇠, 텍스처).
#[derive(Debug, Clone, Copy)]
enum Draw {
    Sprites(u64, u32, u32),
    Batch(u64, u64),
    /// 효과·머티리얼 스프라이트: (파이프라인 열쇠, 텍스처, 시작, 끝)
    Fancy(crate::material2d::FxKey, u64, u32, u32),
}

pub(crate) struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    target: Target,
    main: MainTexture,
    camera: wgpu::Buffer,
    camera_layout: wgpu::BindGroupLayout,
    camera_group: wgpu::BindGroup,
    sprite_pipeline: wgpu::RenderPipeline,
    texture_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    white: GpuTexture,
    /// 이미지 번호 → (GPU 텍스처, 올린 버전).
    textures: HashMap<u64, (GpuTexture, u32)>,
    /// 텍스처를 다시 올린 횟수 (3D 머티리얼 바인드 그룹을 새로 만들 때)
    texture_generation: u64,
    linear_sampler: wgpu::Sampler,
    instances: wgpu::Buffer,
    line_pipeline: wgpu::RenderPipeline,
    lines: wgpu::Buffer,
    timer: Option<GpuTimer>,
    instance_data: Vec<f32>,
    line_data: Vec<f32>,
    draws: Vec<Draw>,
    /// 조명 뒤에 그릴 발광 스프라이트.
    emissive_draws: Vec<Draw>,
    pieces: Vec<[f32; INSTANCE_FLOATS]>,
    materials: crate::material2d::Materials2d,
    fade: crate::fade::Fade,
    normals: crate::normals2d::Normals2d,
    bloom: crate::bloom::Bloom,
    batch_cache: BatchCache,
    /// 이번 프레임에 화면 표시를 기다린 시간 (ns).
    present_wait_ns: u64,
    #[cfg(feature = "ui")]
    ui: Option<egui_wgpu::Renderer>,
    #[cfg(feature = "ui")]
    game_ui: Option<egui_wgpu::Renderer>,
    three: Renderer3d,
    lights2d: crate::light2d::Lights2d,
    /// 마지막 프레임의 렌더 그래프.
    pub report: RenderGraphReport,
    /// 어댑터 이름·백엔드.
    pub adapter: String,
}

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
        let (adapter_name, timestamps) = describe_adapter(&adapter);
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
        let sampler = sprite_sampler(&device);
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
        let three = Renderer3d::new(&device, &queue);
        let lights2d = crate::light2d::Lights2d::new(&device, &camera_layout, &texture_layout);
        let materials =
            crate::material2d::Materials2d::new(&device, &camera_layout, &texture_layout);
        let fade = crate::fade::Fade::new(&device);
        let normals = crate::normals2d::Normals2d::new(&device, &camera_layout, &texture_layout);
        let bloom = crate::bloom::Bloom::new(&device, MAIN_FORMAT);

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
            camera_layout,
            camera_group,
            sprite_pipeline,
            texture_layout,
            sampler,
            white,
            textures: HashMap::new(),
            texture_generation: 0,
            linear_sampler,
            line_pipeline,
            timer,
            instance_data: Vec::new(),
            line_data: Vec::new(),
            draws: Vec::new(),
            emissive_draws: Vec::new(),
            pieces: Vec::new(),
            materials,
            fade,
            normals,
            bloom,
            batch_cache: BatchCache::default(),
            present_wait_ns: 0,
            #[cfg(feature = "ui")]
            ui: None,
            #[cfg(feature = "ui")]
            game_ui: None,
            three,
            lights2d,
            report: RenderGraphReport::default(),
            adapter: adapter_name,
        };
        renderer.rebind_blit();
        Ok(renderer)
    }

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

    pub(crate) fn size(&self) -> (u32, u32) {
        (self.main.width, self.main.height)
    }

    pub(crate) fn present_wait_ns(&self) -> u64 {
        self.present_wait_ns
    }

    pub(crate) fn gpu_ns(&self) -> Option<u64> {
        self.timer.as_ref().and_then(|t| t.latest_ns)
    }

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
            let mut texture = upload_texture(
                &self.device,
                &self.queue,
                &self.texture_layout,
                sampler,
                (image.width, image.height),
                image.settings.srgb,
                &image.rgba,
            );
            texture.linear = image.settings.filter == Filter::Linear;
            self.textures.insert(key, (texture, image.version));
            self.texture_generation += 1;
        }
        self.textures.get(&key).map(|(t, _)| t)
    }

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

        self.materials.prepare_shaders(&self.device, frame);
        self.fade.prepare(&self.queue, frame.fade);
        self.bloom.prepare(
            &self.device,
            &self.queue,
            &self.main.view,
            (width, height),
            frame.bloom,
        );
        self.materials.ensure_stencil(&self.device, (width, height));
        self.build_instances(frame, images, [scale[0], scale[1]]);
        self.build_lines(frame);
        self.lights2d.prepare(
            &self.device,
            &self.queue,
            frame,
            (width, height),
            (&self.texture_layout, &self.linear_sampler),
        );
        self.normals
            .prepare(&self.device, &self.queue, (width, height), &self.lights2d);
        #[expect(clippy::cast_precision_loss, reason = "화면 크기(픽셀)는 f32로 정확")]
        let aspect = width as f32 / height.max(1) as f32;
        let mut uniform = frame_uniform(&frame.three, aspect);
        self.three
            .jitter(&frame.three, &mut uniform, (width, height));
        let sky_image = frame
            .three
            .sky
            .as_ref()
            .filter(|s| s.image != 0)
            .and_then(|s| images.get(AssetId(s.image)).map(|i| (s.image, i)));
        let mips = self.three.prepare_sky(&self.device, &self.queue, sky_image);
        #[expect(clippy::cast_precision_loss, reason = "밉 수는 작다")]
        let mips = mips as f32;
        uniform.sky_info[2] = mips;
        let objects = self.three.prepare(
            &self.device,
            &self.queue,
            &frame.three,
            models,
            &uniform,
            (width, height),
        );
        let mut keys: Vec<u64> = self.three.draws.iter().flat_map(|d| d.material).collect();
        keys.extend(self.three.decal_images());
        for key in keys {
            let _ = self.texture_for(key, images);
        }
        let textures = &self.textures;
        self.three.prepare_materials(
            &self.device,
            self.texture_generation,
            |key| textures.get(&key).map(|(t, _)| &t.view),
            &self.white.view,
        );
        self.three.prepare_decal_images(
            &self.device,
            self.texture_generation,
            |key| textures.get(&key).map(|(t, _)| &t.view),
            &self.white.view,
        );
        objects
    }

    /// 한 프레임을 그린다. `screenshot`이 있으면 메인 텍스처를 PNG로 저장한다.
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
        self.report.materials = self.materials.reports();
        if ui_shot && let Some(ui) = ui.take() {
            let (w, h) = (self.main.width, self.main.height);
            let texture = self.main.texture.clone();
            extra.extend(self.paint_ui(&mut encoder, &texture, MAIN_FORMAT, (w, h), ui));
            readback = Some(self.copy_main(&mut encoder));
        }

        let acquire = engine_platform::time::Instant::now();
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
            let present = engine_platform::time::Instant::now();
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

    /// 스프라이트 하나를 인스턴스 조각(9-슬라이스면 여러 개)으로 `self.pieces`에 펼치고 텍스처 열쇠를 돌려준다.
    fn sprite_pieces(&mut self, sprite: &SpriteData, images: &Assets<Image>) -> u64 {
        let mut pieces = std::mem::take(&mut self.pieces);
        pieces.clear();
        let found = if sprite.missing {
            None
        } else {
            self.texture_for(sprite.image, images)
        };
        let mut sliced = None;
        let (texture_key, size, color, uv) = match found {
            Some(texture) => {
                #[expect(clippy::cast_precision_loss, reason = "이미지 크기는 f32로 정확")]
                let image_size = [texture.width as f32, texture.height as f32];
                let linear = texture.linear;
                let (region, uv) = sprite_uv(sprite.rect, image_size, linear);
                let size = if sprite.size == [0.0, 0.0] {
                    region
                } else {
                    sprite.size
                };
                if sprite.slice.iter().any(|b| *b > 0.0) {
                    let rect = if sprite.rect[2] > 0.0 && sprite.rect[3] > 0.0 {
                        sprite.rect
                    } else {
                        [0.0, 0.0, image_size[0], image_size[1]]
                    };
                    sliced = Some((rect, image_size, linear));
                }
                (sprite.image, size, sprite.color, uv)
            }
            None => (
                0,
                if sprite.size == [0.0, 0.0] {
                    [32.0, 32.0]
                } else {
                    sprite.size
                },
                [1.0, 0.0, 1.0, 1.0],
                [0.0, 0.0, 1.0, 1.0],
            ),
        };
        let size = [size[0] * sprite.scale[0], size[1] * sprite.scale[1]];
        match sliced {
            Some((rect, image, linear)) => {
                pieces.extend(nine_slice(sprite, size, rect, image, linear));
            }
            None => pieces.push(instance(sprite, size, color, uv, sprite.anchor)),
        }
        self.pieces = pieces;
        texture_key
    }

    fn build_instances(&mut self, frame: &ExtractedFrame, images: &Assets<Image>, scale: [f32; 2]) {
        self.instance_data.clear();
        self.draws.clear();
        self.emissive_draws.clear();
        self.materials.clear();
        self.normals.data.clear();
        self.normals.draws.clear();
        let mut normal_maps = frame.normal_sprites.iter().peekable();
        let lighting_on = frame.ambient2d.is_some();
        let half = [1.0 / scale[0], 1.0 / scale[1]];
        let mut pending = frame
            .batches
            .iter()
            .filter(|b| batches::visible(b, half))
            .peekable();
        let count = |len: usize, floats: usize| u32::try_from(len / floats).unwrap_or(u32::MAX);
        for (index, sprite) in frame.sprites.iter().enumerate() {
            while let Some(batch) = pending.next_if(|b| b.sort.draw_cmp(&sprite.sort).is_le()) {
                self.prepare_batch(batch, images, scale);
            }
            let texture_key = self.sprite_pieces(sprite, images);
            if let Some(&(_, normal)) = normal_maps.next_if(|(i, _)| *i == index)
                && self.texture_for(normal, images).is_some()
            {
                let data = &mut self.normals.data;
                let start = count(data.len(), INSTANCE_FLOATS);
                for piece in &self.pieces {
                    data.extend_from_slice(piece);
                }
                let end = count(data.len(), INSTANCE_FLOATS);
                self.normals.draws.push((normal, start, end));
            }
            let fx = usize::try_from(sprite.fx)
                .ok()
                .and_then(|i| frame.fx.get(i));
            match fx {
                Some(fx) if fx.is_mask => {
                    let data = &mut self.materials.mask_data;
                    let start = count(data.len(), INSTANCE_FLOATS);
                    for piece in &self.pieces {
                        data.extend_from_slice(piece);
                    }
                    let end = count(data.len(), INSTANCE_FLOATS);
                    match self.materials.mask_draws.last_mut() {
                        Some((key, _, last)) if *key == texture_key && *last == start => {
                            *last = end;
                        }
                        _ => self.materials.mask_draws.push((texture_key, start, end)),
                    }
                }
                Some(fx) => {
                    let tail = crate::material2d::fx_tail(fx);
                    let data = &mut self.materials.data;
                    let start = count(data.len(), crate::material2d::FX_FLOATS);
                    for piece in &self.pieces {
                        data.extend_from_slice(piece);
                        data.extend_from_slice(&tail);
                    }
                    let end = count(data.len(), crate::material2d::FX_FLOATS);
                    let key = (fx.shader, fx.mask);
                    let target = if fx.emissive && lighting_on {
                        &mut self.emissive_draws
                    } else {
                        &mut self.draws
                    };
                    match target.last_mut() {
                        Some(Draw::Fancy(k, t, _, last))
                            if *k == key && *t == texture_key && *last == start =>
                        {
                            *last = end;
                        }
                        _ => target.push(Draw::Fancy(key, texture_key, start, end)),
                    }
                }
                None => {
                    let start = count(self.instance_data.len(), INSTANCE_FLOATS);
                    for piece in &self.pieces {
                        self.instance_data.extend_from_slice(piece);
                    }
                    let end = count(self.instance_data.len(), INSTANCE_FLOATS);
                    match self.draws.last_mut() {
                        Some(Draw::Sprites(key, _, last))
                            if *key == texture_key && *last == start =>
                        {
                            *last = end;
                        }
                        _ => self.draws.push(Draw::Sprites(texture_key, start, end)),
                    }
                }
            }
        }
        for batch in pending {
            self.prepare_batch(batch, images, scale);
        }
        self.batch_cache.retain(&frame.batches);
        self.upload_instances();
    }

    /// 스프라이트·효과 인스턴스를 GPU 버퍼에 올린다.
    fn upload_instances(&mut self) {
        let bytes: &[u8] = bytemuck::cast_slice(&self.instance_data);
        ensure_capacity(
            &self.device,
            &mut self.instances,
            bytes.len(),
            "sprite instances",
            wgpu::BufferUsages::VERTEX,
        );
        self.queue.write_buffer(&self.instances, 0, bytes);
        self.materials.upload(&self.device, &self.queue);
    }

    fn prepare_batch(&mut self, batch: &BatchData, images: &Assets<Image>, scale: [f32; 2]) {
        let version = images.get(AssetId(batch.image)).map_or(0, |i| i.version);
        let Some(texture) = self.texture_for(batch.image, images) else {
            return;
        };
        #[expect(clippy::cast_precision_loss, reason = "이미지 크기는 f32로 정확")]
        let info = (
            [texture.width as f32, texture.height as f32],
            texture.linear,
            version,
        );
        self.batch_cache.prepare(
            &self.device,
            &self.queue,
            &self.camera_layout,
            scale,
            batch,
            info,
        );
        self.draws.push(Draw::Batch(batch.key, batch.image));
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
                "probe3d" => self.three.draw_probe(encoder),
                "particles3d" => self.three.simulate_particles(encoder),
                "depth3d" => self.three.draw_prepass(encoder),
                "ssao3d" => self.three.draw_ssao(encoder),
                "opaque3d" => self.three.draw_opaque(encoder, stamp(index, false)),
                "decal3d" => self.three.draw_decals(encoder),
                "transparent3d" => self.three.draw_transparent(encoder),
                "taa3d" => self.three.draw_taa(encoder),
                "bloom3d" => self.three.draw_bloom(encoder),
                "exposure3d" => self.three.draw_exposure(encoder),
                "tonemap" => self.three.draw_tonemap(
                    encoder,
                    &self.main.view,
                    plan.clears(index, "main").then_some(clear),
                    stamp(index, false),
                ),
                "debug3d" => self
                    .three
                    .draw_lines(encoder, &self.main.view, stamp(index, false)),
                "mask2d" => {
                    self.draw_masks(encoder, plan.clears(index, "stencil"), stamp(index, false));
                }
                "main2d" => self.draw_main(
                    encoder,
                    (
                        plan.clears(index, "main").then_some(clear),
                        plan.clears(index, "stencil"),
                    ),
                    stamp(index, !has_blit),
                ),
                "emissive2d" => self.draw_emissive(encoder, stamp(index, false)),
                "normals2d" => self.normals.draw(
                    encoder,
                    &self.camera_group,
                    |key| &self.texture(key).bind_group,
                    stamp(index, false),
                ),
                "lights2d" => {
                    self.lights2d.draw_lights(
                        encoder,
                        &self.camera_group,
                        self.normals.group(),
                        stamp(index, false),
                    );
                }
                "bloom" => self.bloom.draw(encoder, &self.main.view),
                "light2d_apply" => {
                    self.lights2d
                        .draw_apply(encoder, &self.main.view, stamp(index, false));
                }
                "ui_game" => self.draw_game_ui(encoder, game_ui),
                "fade" => self
                    .fade
                    .draw(encoder, &self.main.view, stamp(index, false)),
                "screenshot" => readback = Some(self.copy_main(encoder)),
                _ => {}
            }
        }
        readback
    }

    /// 3D 패스 (그림자 → 불투명 → 블룸 → 노출 → 톤매핑).
    fn passes_3d(&self, objects: u32, shadows: bool, opaque: Pass) -> Vec<Pass> {
        vec![
            Pass::new("shadow")
                .writes(&["shadow_map"])
                .draws(if shadows { objects } else { 0 })
                .optional(),
            Pass::new("probe3d")
                .writes(&["probe"])
                .draws(if objects > 0 {
                    self.three.probe_draws()
                } else {
                    0
                })
                .optional(),
            Pass::new("particles3d")
                .writes(&["particles"])
                .draws(if objects > 0 {
                    self.three.gpu_draws()
                } else {
                    0
                })
                .optional(),
            Pass::new("depth3d")
                .writes(&["scene_depth"])
                .draws(if objects > 0 {
                    self.three.prepass_draws()
                } else {
                    0
                })
                .optional(),
            Pass::new("ssao3d")
                .reads(&["scene_depth"])
                .writes(&["ao"])
                .draws(if objects > 0 {
                    self.three.ssao_draws()
                } else {
                    0
                })
                .optional(),
            opaque,
            Pass::new("decal3d")
                .reads(&["scene_depth", "hdr"])
                .writes(&["hdr"])
                .draws(if objects > 0 {
                    self.three.decal_draws()
                } else {
                    0
                })
                .optional(),
            Pass::new("transparent3d")
                .reads(&["hdr", "depth"])
                .writes(&["hdr"])
                .draws(if objects > 0 {
                    self.three.transparent_draws()
                } else {
                    0
                })
                .optional(),
            Pass::new("taa3d")
                .reads(&["hdr", "scene_depth"])
                .writes(&["hdr"])
                .draws(if objects > 0 {
                    self.three.taa_draws()
                } else {
                    0
                })
                .optional(),
            Pass::new("bloom3d")
                .reads(&["hdr"])
                .writes(&["hdr"])
                .draws(if objects > 0 {
                    self.three.bloom_draws()
                } else {
                    0
                })
                .optional(),
            Pass::new("exposure3d")
                .reads(&["hdr"])
                .writes(&["exposure"])
                .draws(if objects > 0 {
                    self.three.exposure_draws()
                } else {
                    0
                })
                .optional(),
            Pass::new("tonemap")
                .reads(if objects > 0 && self.three.exposure_draws() > 0 {
                    &["hdr", "exposure"]
                } else {
                    &["hdr"]
                })
                .writes(&["main"])
                .draws(1),
        ]
    }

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
        if objects > 0 && self.three.ssao_draws() > 0 {
            opaque = opaque.reads(&["ao"]);
        }
        if objects > 0 && self.three.probe_draws() > 0 {
            opaque = opaque.reads(&["probe"]);
        }
        if objects > 0 && self.three.gpu_draws() > 0 {
            opaque = opaque.reads(&["particles"]);
        }
        let draws_2d = u32::try_from(self.draws.len()).unwrap_or(u32::MAX)
            + u32::from(!self.line_data.is_empty());
        let masks = u32::try_from(self.materials.mask_draws.len()).unwrap_or(u32::MAX);
        let mut lights = Pass::new("lights2d")
            .writes(&["light2d"])
            .draws(self.lights2d.draws())
            .optional();
        if self.normals.draws() > 0 {
            lights = lights.reads(&["normals"]);
        }
        let mut main2d = Pass::new("main2d")
            .writes(&["main", "stencil"])
            .draws(draws_2d);
        if masks > 0 {
            main2d = main2d.reads(&["stencil"]);
        }
        let mut passes = self.passes_3d(objects, shadows, opaque);
        passes.extend(vec![
            Pass::new("debug3d")
                .reads(&["main", "depth"])
                .writes(&["main"])
                .draws(if objects > 0 {
                    self.three.line_vertices / 2
                } else {
                    0
                })
                .optional(),
            Pass::new("mask2d")
                .writes(&["stencil"])
                .draws(masks)
                .optional(),
            main2d,
            Pass::new("normals2d")
                .writes(&["normals"])
                .draws(self.normals.draws())
                .optional(),
            lights,
            Pass::new("light2d_apply")
                .reads(&["main", "light2d"])
                .writes(&["main"])
                .draws(u32::from(self.lights2d.draws() > 0))
                .optional(),
            Pass::new("emissive2d")
                .reads(&["main"])
                .writes(&["main"])
                .draws(u32::try_from(self.emissive_draws.len()).unwrap_or(u32::MAX))
                .optional(),
            Pass::new("bloom")
                .reads(&["main"])
                .writes(&["main"])
                .draws(self.bloom.draws())
                .optional(),
            Pass::new("fade")
                .reads(&["main"])
                .writes(&["main"])
                .draws(self.fade.draws())
                .optional(),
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
        ]);
        passes
    }

    fn graph_report(&self, passes: &[Pass], plan: &crate::graph::Schedule) -> RenderGraphReport {
        RenderGraphReport {
            materials: Vec::new(),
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

    fn describe_resources(&self) -> Vec<(String, String)> {
        let (w, h) = self.size();
        let mut out = vec![("main".to_owned(), format!("Rgba8UnormSrgb {w}×{h}"))];
        out.extend(self.three.describe());
        out
    }

    fn texture(&self, key: u64) -> &GpuTexture {
        if key == 0 {
            &self.white
        } else {
            self.textures.get(&key).map_or(&self.white, |(t, _)| t)
        }
    }

    fn stencil_attachment(
        &self,
        clear: bool,
    ) -> Option<wgpu::RenderPassDepthStencilAttachment<'_>> {
        self.materials
            .stencil_view()
            .map(|view| wgpu::RenderPassDepthStencilAttachment {
                view,
                depth_ops: None,
                stencil_ops: Some(wgpu::Operations {
                    load: if clear {
                        wgpu::LoadOp::Clear(0)
                    } else {
                        wgpu::LoadOp::Load
                    },
                    store: wgpu::StoreOp::Store,
                }),
            })
    }

    /// 스프라이트·묶음·효과 그리기 목록을 그린다.
    fn draw_list(&self, pass: &mut wgpu::RenderPass<'_>, draws: &[Draw]) {
        #[derive(PartialEq)]
        enum Bound {
            None,
            Sprites,
            Batch,
            Fancy(crate::material2d::FxKey),
        }
        let mut bound = Bound::None;
        for draw in draws {
            match *draw {
                Draw::Sprites(key, start, end) => {
                    if bound != Bound::Sprites {
                        pass.set_pipeline(&self.sprite_pipeline);
                        pass.set_bind_group(0, &self.camera_group, &[]);
                        pass.set_vertex_buffer(0, self.instances.slice(..));
                        bound = Bound::Sprites;
                    }
                    pass.set_bind_group(1, &self.texture(key).bind_group, &[]);
                    pass.draw(0..6, start..end);
                }
                Draw::Batch(key, image) => {
                    let Some(gpu) = self.batch_cache.gpu.get(&key) else {
                        continue;
                    };
                    if !matches!(bound, Bound::Sprites | Bound::Batch) {
                        pass.set_pipeline(&self.sprite_pipeline);
                    }
                    pass.set_bind_group(0, &gpu.group, &[]);
                    pass.set_vertex_buffer(0, gpu.buffer.slice(..));
                    pass.set_bind_group(1, &self.texture(image).bind_group, &[]);
                    pass.draw(0..6, 0..gpu.count);
                    bound = Bound::Batch;
                }
                Draw::Fancy(fx, key, start, end) => {
                    if bound != Bound::Fancy(fx) {
                        let Some(pipeline) = self.materials.pipeline(fx) else {
                            continue;
                        };
                        pass.set_pipeline(pipeline);
                        pass.set_bind_group(0, &self.camera_group, &[]);
                        pass.set_vertex_buffer(0, self.materials.instances.slice(..));
                        bound = Bound::Fancy(fx);
                    }
                    pass.set_bind_group(1, &self.texture(key).bind_group, &[]);
                    pass.draw(0..6, start..end);
                }
            }
        }
    }

    fn draw_main(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        (clear, clear_stencil): (Option<wgpu::Color>, bool),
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
            depth_stencil_attachment: self.stencil_attachment(clear_stencil),
            timestamp_writes: timestamps,
            ..Default::default()
        });
        pass.set_stencil_reference(1);
        self.draw_list(&mut pass, &self.draws);
        if !self.line_data.is_empty() {
            let vertices = u32::try_from(self.line_data.len() / LINE_FLOATS).unwrap_or(0);
            pass.set_pipeline(&self.line_pipeline);
            pass.set_bind_group(0, &self.camera_group, &[]);
            pass.set_vertex_buffer(0, self.lines.slice(..));
            pass.draw(0..vertices, 0..1);
        }
    }

    /// 마스크 스프라이트 모양을 스텐실에 쓴다.
    fn draw_masks(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        clear: bool,
        timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("mask2d pass"),
            color_attachments: &[],
            depth_stencil_attachment: self.stencil_attachment(clear),
            timestamp_writes: timestamps,
            ..Default::default()
        });
        pass.set_stencil_reference(1);
        pass.set_pipeline(self.materials.mask_pipeline());
        pass.set_bind_group(0, &self.camera_group, &[]);
        pass.set_vertex_buffer(0, self.materials.masks.slice(..));
        for &(key, start, end) in &self.materials.mask_draws {
            pass.set_bind_group(1, &self.texture(key).bind_group, &[]);
            pass.draw(0..6, start..end);
        }
    }

    /// 조명을 받지 않는 발광 스프라이트를 조명 뒤에 그린다.
    fn draw_emissive(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("emissive2d pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &self.main.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: self.stencil_attachment(false),
            timestamp_writes: timestamps,
            ..Default::default()
        });
        pass.set_stencil_reference(1);
        self.draw_list(&mut pass, &self.emissive_draws);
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

    /// UI(egui)를 `target`의 sRGB가 아닌 뷰에 그린다. 먼저 제출할 명령 버퍼를 돌려준다.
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
        // 적용한 변경 목록을 clear 없이 버리면 egui가 패닉한다.
        delta.clear();
        ui.primitives.clear();
        extra
    }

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

    /// 메인 텍스처를 읽기용 버퍼로 복사한다 (행 길이는 256바이트 배수).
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
            return;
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

pub(crate) fn shader(device: &wgpu::Device, label: &str, source: &str) -> wgpu::ShaderModule {
    device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    })
}

pub(crate) fn buffer(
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

pub(crate) fn ensure_capacity(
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

/// 어댑터 이름(백엔드 포함)과 GPU 시간 측정 가능 여부를 알리고 돌려준다.
fn describe_adapter(adapter: &wgpu::Adapter) -> (String, bool) {
    let info = adapter.get_info();
    let timestamps = adapter.features().contains(wgpu::Features::TIMESTAMP_QUERY);
    tracing::info!(
        adapter = %info.name,
        backend = ?info.backend,
        device_type = ?info.device_type,
        gpu_timing = timestamps,
        "GPU 어댑터 선택"
    );
    (format!("{} ({:?})", info.name, info.backend), timestamps)
}

fn sprite_sampler(device: &wgpu::Device) -> wgpu::Sampler {
    device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("sprite sampler"),
        mag_filter: wgpu::FilterMode::Nearest,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    })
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
        depth_stencil: Some(crate::material2d::stencil_state(0, false)),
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
        depth_stencil: Some(crate::material2d::stencil_state(0, false)),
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
        view,
        width,
        height,
        linear: false,
    }
}

/// 영역의 크기와 UV `[u0, v0, u1, v1]`. 선형 필터는 이웃 프레임이 번지지 않게 반 텍셀 안쪽으로.
/// 인스턴스 한 줄 (`INSTANCE_FLOATS`개).
fn instance(
    sprite: &SpriteData,
    size: [f32; 2],
    color: [f32; 4],
    uv: [f32; 4],
    anchor: [f32; 2],
) -> [f32; INSTANCE_FLOATS] {
    let (u0, u1) = if sprite.flip_x {
        (uv[2], uv[0])
    } else {
        (uv[0], uv[2])
    };
    [
        sprite.center[0],
        sprite.center[1],
        size[0],
        size[1],
        sprite.axis[0],
        sprite.axis[1],
        anchor[0],
        anchor[1],
        color[0],
        color[1],
        color[2],
        color[3],
        u0,
        uv[1],
        u1,
        uv[3],
    ]
}

/// 9-슬라이스: 테두리는 이미지 픽셀 크기(× 스케일) 그대로, 가운데만 늘린 조각 최대 9개.
fn nine_slice(
    sprite: &SpriteData,
    size: [f32; 2],
    rect: [f32; 4],
    image: [f32; 2],
    linear: bool,
) -> Vec<[f32; INSTANCE_FLOATS]> {
    let [left, right, top, bottom] = sprite.slice;
    let [rx, ry, rw, rh] = rect;
    let (sx, sy) = (sprite.scale[0], sprite.scale[1]);
    let fit = |a: f32, b: f32, total: f32| {
        let k = if a + b > total && a + b > 0.0 {
            total / (a + b)
        } else {
            1.0
        };
        (a * k, b * k)
    };
    let (wl, wr) = fit(left * sx, right * sx, size[0]);
    let (hb, ht) = fit(bottom * sy, top * sy, size[1]);
    let widths = [wl, size[0] - wl - wr, wr];
    let heights = [hb, size[1] - hb - ht, ht];
    let px_cols = [
        (rx, left),
        (rx + left, rw - left - right),
        (rx + rw - right, right),
    ];
    let px_rows = [
        (ry + rh - bottom, bottom),
        (ry + top, rh - top - bottom),
        (ry, top),
    ];
    let mut out = Vec::with_capacity(9);
    let mut y0 = 0.0;
    for (row, &h) in heights.iter().enumerate() {
        let mut x0 = 0.0;
        for (col, &w) in widths.iter().enumerate() {
            let src = if sprite.flip_x { 2 - col } else { col };
            let (px, pw) = px_cols[src];
            let (py, ph) = px_rows[row];
            if w > 0.0 && h > 0.0 && pw > 0.0 && ph > 0.0 {
                let (_, uv) = sprite_uv([px, py, pw, ph], image, linear);
                let anchor = [
                    (sprite.anchor[0] * size[0] - x0) / w,
                    (sprite.anchor[1] * size[1] - y0) / h,
                ];
                out.push(instance(sprite, [w, h], sprite.color, uv, anchor));
            }
            x0 += w;
        }
        y0 += h;
    }
    out
}

pub(crate) fn sprite_uv(rect: [f32; 4], image: [f32; 2], linear: bool) -> ([f32; 2], [f32; 4]) {
    let [x, y, w, h] = rect;
    if w <= 0.0 || h <= 0.0 {
        return (image, [0.0, 0.0, 1.0, 1.0]);
    }
    let inset = if linear { 0.5 } else { 0.0 };
    (
        [w, h],
        [
            (x + inset) / image[0],
            (y + inset) / image[1],
            (x + w - inset) / image[0],
            (y + h - inset) / image[1],
        ],
    )
}

fn device_linear_sampler(device: &wgpu::Device) -> wgpu::Sampler {
    device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("linear sampler"),
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    })
}

#[cfg(feature = "ui")]
fn game_ui_draws(game: Option<&UiInput>) -> u32 {
    game.map_or(0, |g| u32::try_from(g.primitives.len()).unwrap_or(u32::MAX))
}

#[cfg(not(feature = "ui"))]
fn game_ui_draws(_game: Option<&UiInput>) -> u32 {
    0
}
