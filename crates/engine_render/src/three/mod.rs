//! 3D 렌더러: 구성요소(렌더 대상·기하·그림자·하늘·후처리 등)를 프레임마다 준비시키고 패스 목록을 낸다.
//! 패스 순서: 그림자 → 프로브 → 파티클 → 깊이 프리패스 → SSAO → 불투명 → 데칼 → 불투명 색 복사 → 반투명 → 체적 안개 → TAA → 장면 색 복사 → 블룸 → 노출 → 톤매핑 → 디버그 선.

use engine_asset::Assets;
use engine_graphics::GltfModel;
use glam::{Mat4, Vec3};

use self::frame::{Frame, FrameTextures};
use self::geometry::{Geometry, Lists, PbrKind};
use self::lines::DebugLines;
use self::materials::Materials;
use self::pipelines::ScenePipelines;
use self::post::Post;
use self::prepass::Prepass;
use self::probe::Probes;
use self::shadow::Shadows;
use self::sky::Sky;
use self::targets::Targets;
use crate::gpu;
use crate::three::extract::Frame3d;

pub(crate) mod decal;
pub(crate) mod extract;
pub(crate) mod frame;
pub(crate) mod geometry;
pub(crate) mod gpu_particles;
mod lines;
mod materials;
pub(crate) mod occlusion;
mod passes;
mod pipelines;
mod post;
mod prepass;
pub(crate) mod probe;
mod probe_grid;
mod scene_color;
mod shaders;
pub(crate) mod shadow;
mod sky;
pub(crate) mod ssao;
pub(crate) mod taa;
mod targets;
pub(crate) mod water;

pub(crate) use self::frame::{FrameUniform, frame_uniform};
pub(crate) use self::geometry::ObjectUniform;
pub(crate) use self::targets::HDR_FORMAT;

/// 물결 좌표를 접는 주기 (m).
const WAVE_PERIOD_M: f64 = 4096.0;

/// 3D 색 패스가 그리는 범위.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// 불투명·하늘·반투명 한 번에
    All,
    /// 불투명·하늘 (데칼 앞)
    Opaque,
    /// 반투명 (데칼 뒤)
    Transparent,
}

/// 3D 렌더러: 구성요소를 묶어 한 프레임을 준비하고 그린다.
pub(crate) struct Renderer3d {
    targets: Targets,
    frame: Frame,
    /// 프레임 그룹이 묶은 텍스처 (차폐 켬, 프리패스 깊이 크기, 장면 색 세대, 프로브 격자 세대)
    frame_key: (bool, Option<(u32, u32)>, u32, u32),
    grid: probe_grid::ProbeGrid,
    /// 이번 프레임 격자 (자원 설명용)
    grid_data: Option<extract::Grid3dData>,
    scene: scene_color::SceneColor,
    geometry: Geometry,
    materials: Materials,
    pipelines: ScenePipelines,
    shadows: Shadows,
    prepass: Prepass,
    sky: Sky,
    post: Post,
    lines: DebugLines,
    ssao: ssao::Ssao,
    decals: decal::Decals,
    occlusion: occlusion::Occlusion,
    water: water::Water,
    fog: water::Volumetric,
    taa: taa::Taa,
    probes: Probes,
    particles: gpu_particles::GpuParticles,
    /// 화면 크기 (톤매핑이 쓰는 크기)
    output: (u32, u32),
}

impl Renderer3d {
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let frame_layout = frame::layout(device);
        let geometry = Geometry::new(device);
        let materials = Materials::new(device, queue);
        let shadows = Shadows::new(device, geometry.layout());
        let sky = Sky::new(device, queue, &frame_layout);
        let ssao = ssao::Ssao::new(
            device,
            gpu::solid_texture(device, queue, "ssao none", [255; 4]),
        );
        let scene = scene_color::SceneColor::new(device, queue);
        let grid = probe_grid::ProbeGrid::new(device);
        let layouts = [&frame_layout, geometry.layout(), materials.layout()];
        let probes = Probes::new(device, &layouts);
        let pipelines = ScenePipelines::new(device, &layouts, 1);
        let textures = FrameTextures {
            shadow: shadows.view(),
            shadow_sampler: shadows.sampler(),
            sky: sky.view(),
            sampler: materials.sampler(),
            ao: ssao.view(),
            probes: probes.array(),
            scene: scene.view(),
            depth: scene.no_depth(),
            grid: grid.view(),
        };
        let decals = decal::Decals::new(device, &frame_layout);
        let fog = water::Volumetric::new(device, &frame_layout);
        let frame = Frame::new(device, frame_layout, &textures);
        Self {
            targets: Targets::new(),
            frame,
            frame_key: (false, None, 0, 0),
            scene,
            grid,
            grid_data: None,
            prepass: Prepass::new(device, &shadows, &geometry),
            geometry,
            materials,
            pipelines,
            shadows,
            sky,
            post: Post::new(device),
            lines: DebugLines::new(device),
            ssao,
            decals,
            occlusion: occlusion::Occlusion::new(device),
            water: water::Water::new(device),
            fog,
            taa: taa::Taa::new(device),
            probes,
            particles: gpu_particles::GpuParticles::new(device),
            output: (0, 0),
        }
    }

    /// 그리는 크기·표본 수에 맞는 대상을 준비하고(`upscaled` = 화면 크기로 키운 색이 필요하면 그 크기), 바뀐 것에 딸린 자원을 다시 만든다.
    fn ensure_targets(
        &mut self,
        device: &wgpu::Device,
        size: (u32, u32),
        samples: u32,
        upscaled: Option<(u32, u32)>,
    ) {
        let changed = self.targets.ensure(device, size, samples);
        let grown = self.targets.ensure_upscaled(device, upscaled);
        if changed.samples {
            let layouts = [
                self.frame.layout(),
                self.geometry.layout(),
                self.materials.layout(),
            ];
            self.pipelines = ScenePipelines::new(device, &layouts, samples);
            self.sky.rebuild(device, self.frame.layout(), samples);
        }
        if changed.views || grown {
            self.taa.reset();
            if let Some((hdr, size)) = self.targets.post() {
                self.post.bind(device, hdr, size);
            }
        }
    }

    /// 한 프레임을 준비한다 (`size` = 그리는 크기, `output` = 화면 크기). 반환: 그릴 물체 수.
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &Frame3d,
        models: &Assets<GltfModel>,
        uniform: &FrameUniform,
        (size, output): ((u32, u32), (u32, u32)),
    ) -> u32 {
        self.geometry.begin();
        self.lines.clear();
        if !frame.active {
            return 0;
        }
        self.lines
            .prepare(device, queue, &frame.lines, &uniform.view_proj);
        let upscaled = (frame.options.taa && size != output).then_some(output);
        self.ensure_targets(device, size, frame.options.msaa.max(1), upscaled);
        self.output = output;
        let layouts = [
            self.frame.layout(),
            self.geometry.layout(),
            self.materials.layout(),
        ];
        self.pipelines
            .prepare_shaders(device, &layouts, &frame.shaders);
        self.prepare_depth_readers(device, queue, frame, uniform, size);
        self.probes.choose(queue, &frame.probes, uniform);
        self.grid
            .prepare(device, queue, frame.grid.as_ref(), uniform);
        self.grid_data = frame.grid;
        let to_world = frame.view.inverse();
        let view = gpu_particles::ParticleView {
            eye: frame.eye,
            dt: frame.dt,
            view_proj: uniform.view_proj,
            right: to_world.transform_vector3(Vec3::X),
            up: to_world.transform_vector3(Vec3::Y),
            exposure: uniform.params[0],
        };
        self.particles.prepare(
            device,
            queue,
            &frame.gpu_emitters,
            &view,
            self.targets.samples(),
        );
        self.geometry.collect(device, queue, frame, models);
        self.shadows.write_views(queue, uniform);
        self.geometry.build_batches(
            frame,
            uniform,
            &Lists {
                tiles: self
                    .occlusion
                    .tiles
                    .as_ref()
                    .filter(|_| frame.options.occlusion),
                capture: self.probes.baking() || self.grid.baking(),
                shadow_layers: self.shadows.count(),
            },
        );
        self.geometry.upload(device, queue);
        self.frame.write(queue, uniform);
        self.post.prepare(
            device,
            queue,
            frame,
            self.targets.post().map(|(hdr, _)| hdr),
            output,
        );
        self.sky.set_on(uniform.sky_top[3] > 0.5);
        self.geometry.count()
    }

    /// 하늘 이미지를 바꾼다 (`None`이면 이미지 없음). 반환: 밉 수.
    pub(crate) fn prepare_sky(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        image: Option<(u64, &engine_asset::Image)>,
    ) -> u32 {
        if self.sky.set_image(device, queue, image) {
            self.rebind_frame(device);
        }
        self.sky.mips()
    }

    /// 깊이 프리패스가 필요한지 정하고, 그 깊이를 읽는 것들(SSAO·가림 컬링·물·체적 안개·데칼·TAA)을 준비한다.
    fn prepare_depth_readers(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &Frame3d,
        uniform: &FrameUniform,
        size: (u32, u32),
    ) {
        let samples = self.targets.samples();
        let refracting = frame.waters.iter().any(|w| w.refraction > 0.0);
        self.scene.ensure(device, size, refracting);
        self.ssao.on = frame.post.ambient_occlusion > 0.0;
        self.prepass.set(
            self.ssao.on
                || frame.post.screen_reflections > 0.0
                || frame.options.taa
                || frame.options.occlusion
                || !frame.waters.is_empty()
                || frame.volumetric.is_some()
                || !frame.decals.is_empty()
                || (samples > 1 && self.lines.vertices() > 0),
        );
        if self.prepass.on() {
            if self.ssao.ensure(device, size) {
                self.taa.reset();
                self.occlusion.reset();
                self.fog.reset();
            }
            self.ssao.prepare(
                queue,
                uniform.view_proj,
                uniform.inv_view_proj,
                frame.post.ao_radius,
                frame.post.ambient_occlusion,
            );
        }
        self.prepare_occlusion(device, frame, uniform, size);
        let depth = self.ssao.depth().filter(|_| self.prepass.on());
        #[expect(
            clippy::cast_possible_truncation,
            reason = "물결 기준점: 4096 m 주기로 접은 값이라 f32로 충분하다"
        )]
        let anchor = (
            frame.eye.x.rem_euclid(WAVE_PERIOD_M) as f32,
            frame.eye.z.rem_euclid(WAVE_PERIOD_M) as f32,
        );
        self.water.prepare(
            device,
            queue,
            &frame.waters,
            depth,
            &water::WaterTarget {
                frame_layout: self.frame.layout(),
                opaque: self.scene.opaque(),
                samples,
                time: frame.time,
                anchor,
            },
        );
        self.fog.prepare(device, queue, frame.volumetric, depth);
        let key = (
            self.ssao.on,
            self.ssao.size(),
            self.scene.generation(),
            self.grid.generation(),
        );
        if key != self.frame_key {
            self.frame_key = key;
            self.rebind_frame(device);
        }
        self.decals.prepare(
            device,
            queue,
            &frame.decals,
            self.ssao.depth().filter(|_| self.prepass.on()),
            samples,
        );
        if let (Some(hdr), Some(depth)) = (self.targets.hdr(), self.ssao.depth()) {
            let history = self.targets.post().map_or(size, |(_, size)| size);
            self.taa.prepare(
                device,
                queue,
                (hdr, depth),
                uniform.inv_view_proj,
                (size, history),
            );
        }
    }

    /// 가림 컬링이 켜져 있으면 이번 프레임 깊이를 찍을 준비를 한다.
    fn prepare_occlusion(
        &mut self,
        device: &wgpu::Device,
        frame: &Frame3d,
        uniform: &FrameUniform,
        size: (u32, u32),
    ) {
        let Some(depth) = self.ssao.depth().filter(|_| frame.options.occlusion) else {
            self.occlusion.disable();
            return;
        };
        #[expect(
            clippy::cast_precision_loss,
            reason = "화면 픽셀 수는 f32로 정확히 표현된다"
        )]
        let aspect = size.0 as f32 / size.1.max(1) as f32;
        let scale = 1.0 / (frame.fov.max(0.01) * 0.5).tan();
        self.occlusion.prepare(
            device,
            depth,
            size,
            occlusion::View {
                projection: Mat4::from_cols_array_2d(&uniform.view_proj),
                eye: frame.eye,
                scale: (scale / aspect.max(1e-4), scale),
            },
        );
    }

    /// 프레임 묶음이 읽는 텍스처가 바뀌었으면 다시 묶는다.
    fn rebind_frame(&mut self, device: &wgpu::Device) {
        let textures = FrameTextures {
            shadow: self.shadows.view(),
            shadow_sampler: self.shadows.sampler(),
            sky: self.sky.view(),
            sampler: self.materials.sampler(),
            ao: self.ssao.view(),
            probes: self.probes.array(),
            scene: self.scene.view(),
            depth: self.ssao.depth().unwrap_or(self.scene.no_depth()),
            grid: self.grid.view(),
        };
        self.frame.rebind(device, &textures);
        let faces = self.probes.face_groups(device, &self.frame, &textures);
        let grid_faces = self.grid.face_groups(device, &self.frame, &textures);
        self.probes.set_face_groups(faces);
        self.grid.set_face_groups(grid_faces);
    }

    /// 이번 프레임이 쓰는 이미지 번호를 `keys`에 넣는다 (머티리얼·데칼).
    pub(crate) fn image_keys(&self, keys: &mut Vec<u64>) {
        keys.extend(self.geometry.draws.iter().flat_map(|d| d.material));
        keys.extend_from_slice(self.decals.image_keys());
    }

    /// 머티리얼·데칼 이미지의 바인드 그룹을 만든다 (`generation`이 바뀌면 = 텍스처를 다시 올렸으면 새로).
    pub(crate) fn prepare_images<'a>(
        &mut self,
        device: &wgpu::Device,
        generation: u64,
        view: impl Fn(u64) -> Option<&'a wgpu::TextureView> + Copy,
        white: &wgpu::TextureView,
    ) {
        self.materials.prepare(
            device,
            generation,
            self.geometry.draws.iter().map(|d| d.material),
            view,
            white,
        );
        self.decals
            .prepare_images(device, generation, self.materials.sampler(), view, white);
    }

    /// 제출한 뒤: 가림 컬링 읽기를 시작한다.
    pub(crate) fn after_submit(&self) {
        self.occlusion.after_submit();
    }

    /// 지난 프레임 카메라를 프레임 값에 넣고, TAA가 켜져 있으면 이번 프레임 투영을 흔든다 (`prepare` 전에, `size` = 그리는 크기, `output` = 화면 크기).
    pub(crate) fn jitter(
        &mut self,
        frame: &Frame3d,
        uniform: &mut FrameUniform,
        (size, output): ((u32, u32), (u32, u32)),
    ) {
        self.grid
            .begin(frame.grid.as_ref().filter(|_| frame.active), uniform);
        let reflections = frame.post.screen_reflections;
        self.scene.begin(
            reflections > 0.0 && frame.active,
            frame.eye,
            size,
            reflections,
            uniform,
        );
        self.taa.jitter(
            frame.options.taa && frame.active,
            frame.eye,
            &mut uniform.view_proj,
            &mut uniform.inv_view_proj,
            size,
            size != output,
        );
    }

    /// 데칼이나 굴절이 있으면 불투명 → 데칼 → 반투명 패스로 나눈다.
    fn split(&self) -> bool {
        self.decals.count() > 0 || self.scene.refracting()
    }

    fn color_pass(&self, encoder: &mut wgpu::CommandEncoder, phase: Phase) {
        let (Some(hdr), Some(depth)) = (self.targets.hdr(), self.targets.depth()) else {
            return;
        };
        let msaa = self.targets.msaa();
        // 굴절이 읽을 불투명 색은 MSAA여도 한 번 해상한다 (데칼이 있으면 데칼 패스에서)
        let early = self.scene.refracting() && self.decals.count() == 0;
        let resolve = msaa.is_some() && (phase != Phase::Opaque || early);
        let load = phase == Phase::Transparent;
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(match phase {
                Phase::Transparent => "transparent3d pass",
                _ => "opaque3d pass",
            }),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: msaa.unwrap_or(hdr),
                depth_slice: None,
                resolve_target: resolve.then_some(hdr),
                ops: wgpu::Operations {
                    load: if load {
                        wgpu::LoadOp::Load
                    } else {
                        wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
                    },
                    store: if resolve && phase != Phase::Opaque {
                        wgpu::StoreOp::Discard
                    } else {
                        wgpu::StoreOp::Store
                    },
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: Some(wgpu::Operations {
                    load: if load {
                        wgpu::LoadOp::Load
                    } else {
                        wgpu::LoadOp::Clear(0.0) // reverse-Z: 0 = 먼 곳
                    },
                    store: if phase == Phase::Opaque
                        || (self.lines.vertices() > 0 && self.targets.samples() == 1)
                    {
                        wgpu::StoreOp::Store
                    } else {
                        wgpu::StoreOp::Discard
                    },
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            ..Default::default()
        });
        let frame_group = self.frame.group();
        pass.set_bind_group(0, frame_group, &[]);
        pass.set_bind_group(1, self.geometry.group(), &[]);
        let mut sky_drawn = phase == Phase::Transparent;
        for batch in &self.geometry.batches {
            let blend = batch.kind == PbrKind::Blend;
            if (phase == Phase::Opaque && blend) || (phase == Phase::Transparent && !blend) {
                continue;
            }
            let Some(material) = self
                .materials
                .get(&batch.material)
                .filter(|_| self.geometry.has_mesh(&batch.mesh))
            else {
                continue;
            };
            if blend && !sky_drawn {
                self.sky.draw(&mut pass, frame_group);
                pass.set_bind_group(1, self.geometry.group(), &[]);
                sky_drawn = true;
            }
            pass.set_pipeline(self.pipelines.get(batch.kind, batch.shader));
            pass.set_bind_group(2, material, &[]);
            self.geometry.draw(&mut pass, batch);
        }
        if !sky_drawn {
            self.sky.draw(&mut pass, frame_group);
        }
        if phase != Phase::Opaque {
            self.water.draw(&mut pass, frame_group);
            self.particles.draw(&mut pass);
        }
    }

    /// 사용자 표면 셰이더의 컴파일 결과.
    pub(crate) fn material_reports(&self) -> Vec<engine_graphics::MaterialReport> {
        self.pipelines.reports()
    }

    /// 렌더 그래프 보고에 넣을 자원 설명.
    pub(crate) fn describe(&self) -> Vec<(String, String)> {
        let mut out = vec![("shadow_map".to_owned(), self.shadows.describe())];
        if let Some((w, h)) = self.targets.size() {
            out.push((
                "hdr".to_owned(),
                format!("Rgba16Float {w}×{h} (MSAA {}×)", self.targets.samples()),
            ));
            if (w, h) != self.output {
                let (ow, oh) = self.output;
                out.push((
                    "upscale".to_owned(),
                    if self.targets.post().is_some_and(|(_, s)| s == self.output) {
                        format!("{w}×{h} → {ow}×{oh} (TAA 이력에 모아 키움)")
                    } else {
                        format!("{w}×{h} → {ow}×{oh} (톤매핑에서 키움)")
                    },
                ));
            }
            out.push(("gpu_particles".to_owned(), self.particles.describe()));
            out.push(("probes".to_owned(), self.probes.describe()));
            if let Some(grid) = self.grid.describe(self.grid_data.as_ref()) {
                out.push(("probe_grid".to_owned(), grid));
            }
            if let Some(scene) = self.scene.describe() {
                out.push(("scene_color".to_owned(), scene));
            }
            if self.prepass.on() {
                out.push((
                    "ao".to_owned(),
                    if self.ssao.on {
                        format!("R8Unorm {w}×{h} (SSAO 표본 16, 흐림 5×5)")
                    } else {
                        "끔 (프리패스 깊이만)".to_owned()
                    },
                ));
            }
            out.push((
                "depth".to_owned(),
                format!("Depth32Float {w}×{h} (reverse-Z)"),
            ));
        }
        out.push((
            "meshes".to_owned(),
            format!("{}개 GPU에 올라감", self.geometry.mesh_count()),
        ));
        out.push(("stats3d".to_owned(), self.geometry.stats.describe()));
        out.push((
            "materials".to_owned(),
            format!("{}개 바인드 그룹", self.materials.len()),
        ));
        out.push(("sky".to_owned(), self.sky.describe()));
        out
    }
}
