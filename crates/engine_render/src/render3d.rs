//! 3D 패스: 그림자(해 캐스케이드·스폿·점광원 큐브, 깊이 배열) → 불투명·컷아웃·하늘·반투명 PBR(HDR + reverse-Z) → 톤매핑.

use std::collections::{HashMap, HashSet};

use bytemuck::{Pod, Zeroable};
use engine_asset::{AssetId, Assets};
use engine_graphics::{GltfModel, MeshData};
use glam::{Mat4, Vec3};

use crate::extract::{Frame3d, MeshKey};
use crate::gpu::{self, DEPTH_FORMAT};
use crate::probe::CUBE_FACES;
use crate::shaders;

/// 3D 장면 색 형식 (선형 HDR).
pub(crate) const HDR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// 그림자 층 한 변 (텍셀).
pub(crate) const SHADOW_SIZE: u32 = 1024;
/// 그림자 층 수 (해 캐스케이드 3 + 로컬 빛).
pub(crate) const SHADOW_LAYERS: usize = 12;
/// 해 캐스케이드 수.
const CASCADES: usize = 3;
/// 캐스케이드 끝 거리 (카메라 앞, m).
const CASCADE_SPLITS: [f32; CASCADES] = [8.0, 25.0, 70.0];
/// 물체 하나의 버퍼 크기 (바이트).
const OBJECT_STRIDE: u64 = std::mem::size_of::<ObjectUniform>() as u64;
/// 처음 만드는 버퍼에 들어가는 물체·인스턴스 수.
const INITIAL_OBJECTS: u64 = 64;
const INITIAL_INSTANCES: u64 = 256;
/// 인스턴스 하나(물체 번호 u32)의 크기 (바이트).
const INSTANCE_BYTES: u64 = 4;
/// 스토리지 버퍼 최소 크기 (바이트).
const MIN_STORAGE_BYTES: u64 = 256;
/// 그림자 버퍼에서 층 하나가 차지하는 간격 (동적 오프셋 정렬 단위, 바이트).
const SHADOW_STRIDE: u64 = 256;
/// 4×4 행렬 하나의 크기 (바이트).
const MAT4_BYTES: u64 = 64;
const VERTEX_FLOATS: usize = 12;
const LINE3_FLOATS: usize = 7;
/// 디버그 선 버퍼의 처음 크기 (바이트).
const INITIAL_LINE_BYTES: u64 = 1024;
/// 톤매핑 설정 유니폼의 f32 수.
const POST_FLOATS: usize = 12;
/// 자동 노출이 평균 휘도를 줄여 가는 단계의 한 변 (텍셀).
const EXPOSURE_LEVELS: [u32; 4] = [64, 16, 4, 1];

/// 로컬 빛 하나 (점·스폿).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct LocalUniform {
    pub pos_range: [f32; 4],
    pub color: [f32; 4],
    pub dir_cos: [f32; 4],
    pub extra: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct FrameUniform {
    pub view_proj: [[f32; 4]; 4],
    pub inv_view_proj: [[f32; 4]; 4],
    pub ambient: [f32; 4],
    pub params: [f32; 4],
    pub forward: [f32; 4],
    pub dir_dirs: [[f32; 4]; 4],
    pub dir_colors: [[f32; 4]; 4],
    pub locals: [LocalUniform; 16],
    pub shadow_mats: [[[f32; 4]; 4]; SHADOW_LAYERS],
    pub shadow_params: [f32; 4],
    pub cascade_splits: [f32; 4],
    pub sky_top: [f32; 4],
    pub sky_horizon: [f32; 4],
    pub sky_bottom: [f32; 4],
    pub sky_info: [f32; 4],
    pub fog: [f32; 4],
    pub fog_params: [f32; 4],
    pub ao_params: [f32; 4],
    pub probes: [[f32; 4]; 8],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct ObjectUniform {
    pub model: [[f32; 4]; 4],
    pub normal: [[f32; 4]; 4],
    pub base_color: [f32; 4],
    pub emissive: [f32; 4],
    pub params: [f32; 4],
    pub extra: [f32; 4],
    pub _pad: [[f32; 4]; 4],
}

struct GpuMesh {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    count: u32,
}

/// 머티리얼 텍스처 다섯 장 (기본색, 금속성·거칠기, 노멀, 차폐, 발광). 0 = 기본 (흰색·평평한 노멀).
pub(crate) type MaterialKey = [u64; 5];

pub(crate) struct Draw {
    pub mesh: MeshKey,
    pub material: MaterialKey,
    pub blend: bool,
    pub double_sided: bool,
}

/// 한 번에 그리는 묶음: 같은 메시·머티리얼·파이프라인의 인스턴스 범위 (인스턴스 목록 안).
#[derive(Debug, Clone)]
struct Batch {
    mesh: MeshKey,
    material: MaterialKey,
    kind: PbrKind,
    first: u32,
    count: u32,
}

/// 3D 그리기 통계 (마지막 프레임).
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Stats3d {
    pub objects: u32,
    pub culled: u32,
    /// 가림 컬링으로 뺀 물체
    pub occluded: u32,
    pub batches: u32,
    pub triangles: u64,
    pub shadow_batches: u32,
    pub shadow_instances: u32,
    /// LOD로 바꾼 물체, 거리로 뺀 물체
    pub lod: (u32, u32),
}

pub(crate) struct Renderer3d {
    opaque_pipeline: wgpu::RenderPipeline,
    double_pipeline: wgpu::RenderPipeline,
    blend_pipeline: wgpu::RenderPipeline,
    sky_pipeline: wgpu::RenderPipeline,
    shadow_pipeline: wgpu::RenderPipeline,
    tonemap_pipeline: wgpu::RenderPipeline,
    prepass_pipeline: wgpu::RenderPipeline,
    /// 불투명 패스 MSAA 표본 수 (파이프라인·타깃이 맞춰져 있음)
    samples: u32,
    msaa_color: Option<wgpu::TextureView>,
    ssao: crate::ssao::Ssao,
    decals: crate::decal::Decals,
    occlusion: crate::occlusion::Occlusion,
    water_fog: crate::water::WaterFog,
    taa: crate::taa::Taa,
    probe_targets: crate::probe::ProbeTargets,
    capture: Capture,
    particles: crate::gpu_particles::GpuParticles,
    hdr_texture: Option<wgpu::Texture>,
    /// 이번 프레임에 깊이 프리패스를 그린다
    prepass: bool,
    /// 프레임 그룹이 묶은 차폐 텍스처 (켬, 크기)
    frame_ao: (bool, (u32, u32)),
    frame_layout: wgpu::BindGroupLayout,
    frame_buffer: wgpu::Buffer,
    frame_group: wgpu::BindGroup,
    shadow_buffer: wgpu::Buffer,
    shadow_group: wgpu::BindGroup,
    shadow_view: wgpu::TextureView,
    shadow_layers: Vec<wgpu::TextureView>,
    shadow_sampler: wgpu::Sampler,
    sky: SkyTexture,
    material_layout: wgpu::BindGroupLayout,
    material_sampler: wgpu::Sampler,
    materials: HashMap<MaterialKey, wgpu::BindGroup>,
    material_generation: u64,
    flat_normal: wgpu::TextureView,
    object_layout: wgpu::BindGroupLayout,
    objects: wgpu::Buffer,
    instances: wgpu::Buffer,
    object_group: wgpu::BindGroup,
    object_data: Vec<ObjectUniform>,
    instance_data: Vec<u32>,
    batches: Vec<Batch>,
    shadow_batches: Vec<Vec<Batch>>,
    /// 마지막 프레임 그리기 통계
    pub stats: Stats3d,
    tonemap_layout: wgpu::BindGroupLayout,
    tonemap_group: Option<wgpu::BindGroup>,
    post: PostResources,
    hdr: Option<(wgpu::TextureView, wgpu::TextureView, u32, u32)>,
    meshes: HashMap<MeshKey, GpuMesh>,
    pub draws: Vec<Draw>,
    /// `draws`마다 프레임 물체 번호
    drawn: Vec<usize>,
    /// 프레임 물체를 그릴 순서 (프레임마다 다시 채움)
    order: Vec<usize>,
    pub shadows: bool,
    /// 이번 프레임에 그릴 그림자 층 수
    pub shadow_count: usize,
    sky_on: bool,
    line_pipeline: wgpu::RenderPipeline,
    line_camera: wgpu::Buffer,
    line_group: wgpu::BindGroup,
    line_buffer: wgpu::Buffer,
    line_data: Vec<f32>,
    pub line_vertices: u32,
}

/// 후처리: HDR 블룸, 자동 노출 단계(64·16·4·1 + 적응), 톤매핑 설정.
struct PostResources {
    bloom: crate::bloom::Bloom,
    layout: wgpu::BindGroupLayout,
    first: wgpu::RenderPipeline,
    down: wgpu::RenderPipeline,
    adapt: wgpu::RenderPipeline,
    /// (뷰, 이 단계를 읽는 그룹)
    levels: Vec<(wgpu::TextureView, wgpu::BindGroup)>,
    adapted: wgpu::TextureView,
    settings: wgpu::Buffer,
    hdr_read: Option<wgpu::BindGroup>,
    auto: bool,
    blend: f64,
    size: (u32, u32),
}

/// 하늘 이미지 (밉 체인, 거칠기만큼 흐린 반사에 쓴다).
struct SkyTexture {
    key: (u64, u32),
    view: wgpu::TextureView,
    mips: u32,
}

fn object_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    objects: &wgpu::Buffer,
    instances: &wgpu::Buffer,
) -> wgpu::BindGroup {
    let resources = [objects.as_entire_binding(), instances.as_entire_binding()];
    gpu::bind_group(device, "3d objects", layout, &resources)
}

fn storage_buffer(device: &wgpu::Device, label: &str, size: u64) -> wgpu::Buffer {
    let usage = wgpu::BufferUsages::STORAGE;
    gpu::buffer(device, label, size.max(MIN_STORAGE_BYTES), usage)
}

struct Layouts {
    frame: wgpu::BindGroupLayout,
    object: wgpu::BindGroupLayout,
    shadow: wgpu::BindGroupLayout,
    camera: wgpu::BindGroupLayout,
    material: wgpu::BindGroupLayout,
    tonemap: wgpu::BindGroupLayout,
}

fn layouts(device: &wgpu::Device) -> Layouts {
    let all = wgpu::ShaderStages::VERTEX_FRAGMENT;
    let vertex = wgpu::ShaderStages::VERTEX;
    let float = gpu::FILTERABLE;
    let filtering = wgpu::SamplerBindingType::Filtering;
    let depth_array = wgpu::TextureViewDimension::D2Array;
    let cube_array = wgpu::TextureViewDimension::CubeArray;
    Layouts {
        frame: gpu::layout(
            device,
            "3d frame layout",
            &[
                gpu::uniform_entry(0, all),
                gpu::texture_entry_of(1, wgpu::TextureSampleType::Depth, depth_array),
                gpu::sampler_entry(2, wgpu::SamplerBindingType::Comparison),
                gpu::texture_entry(3, float),
                gpu::sampler_entry(4, filtering),
                gpu::texture_entry(5, float),
                gpu::texture_entry_of(6, float, cube_array),
            ],
        ),
        object: gpu::layout(
            device,
            "3d object layout",
            &[
                gpu::storage_entry(0, all, true),
                gpu::storage_entry(1, all, true),
            ],
        ),
        shadow: gpu::layout(
            device,
            "shadow layout",
            &[gpu::dynamic_uniform_entry(0, vertex)],
        ),
        camera: gpu::layout(
            device,
            "debug3d camera layout",
            &[gpu::uniform_entry(0, vertex)],
        ),
        material: gpu::layout(
            device,
            "3d material layout",
            &[
                gpu::texture_entry(0, float),
                gpu::texture_entry(1, float),
                gpu::texture_entry(2, float),
                gpu::texture_entry(3, float),
                gpu::texture_entry(4, float),
                gpu::sampler_entry(5, filtering),
            ],
        ),
        tonemap: gpu::layout(
            device,
            "tonemap layout",
            &[
                gpu::texture_entry(0, gpu::UNFILTERABLE),
                gpu::texture_entry(1, gpu::UNFILTERABLE),
                gpu::uniform_entry(2, wgpu::ShaderStages::FRAGMENT),
            ],
        ),
    }
}

/// 1×1 텍스처 하나.
fn solid_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    rgba: [u8; 4],
) -> wgpu::TextureView {
    upload_mips(device, queue, label, (1, 1), &rgba, false).0
}

/// 한 단계 작은 밉 (2×2 상자 평균).
fn half_mip(level: &[u8], (w, h): (u32, u32)) -> (Vec<u8>, (u32, u32)) {
    let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
    let mut next = vec![0u8; (nw * nh * 4) as usize];
    for y in 0..nh {
        for x in 0..nw {
            for c in 0..4 {
                let mut sum = 0u32;
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let (sx, sy) = ((x * 2 + dx).min(w - 1), (y * 2 + dy).min(h - 1));
                    sum += u32::from(level[((sy * w + sx) * 4 + c) as usize]);
                }
                next[((y * nw + x) * 4 + c) as usize] = u8::try_from(sum / 4).unwrap_or(u8::MAX);
            }
        }
    }
    (next, (nw, nh))
}

/// RGBA8 이미지를 밉 체인과 함께 올린다.
fn upload_mips(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    (width, height): (u32, u32),
    rgba: &[u8],
    srgb: bool,
) -> (wgpu::TextureView, u32) {
    let mips = 32 - width.max(height).max(1).leading_zeros();
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: mips,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: gpu::rgba8(srgb),
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let mut level: Vec<u8> = rgba.to_vec();
    let mut size = (width, height);
    for mip in 0..mips {
        gpu::write_rgba8(queue, &texture, mip, size, &level);
        (level, size) = half_mip(&level, size);
    }
    (
        texture.create_view(&wgpu::TextureViewDescriptor::default()),
        mips,
    )
}

impl Renderer3d {
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let l = layouts(device);
        let frame_buffer = gpu::uniform_for::<FrameUniform>(device, "3d frame");
        let shadow_buffer = gpu::uniform_buffer(
            device,
            "shadow layers",
            SHADOW_STRIDE * (SHADOW_LAYERS as u64 + 1),
        );
        let (shadow_view, shadow_layers) = shadow_textures(device);
        let (shadow_sampler, material_sampler) = samplers(device);
        let sky = SkyTexture {
            key: (0, 0),
            view: solid_texture(device, queue, "sky none", [255; 4]),
            mips: 1,
        };
        let shadow_group = shadow_group(device, &l.shadow, &shadow_buffer);
        let objects = storage_buffer(device, "3d objects", OBJECT_STRIDE * INITIAL_OBJECTS);
        let instances = storage_buffer(device, "3d instances", INSTANCE_BYTES * INITIAL_INSTANCES);
        let object_group = object_group(device, &l.object, &objects, &instances);
        let (line_pipeline, line_camera, line_group, line_buffer) =
            line_resources(device, &l.camera);
        let ssao =
            crate::ssao::Ssao::new(device, solid_texture(device, queue, "ssao none", [255; 4]));
        let probe_targets = crate::probe::ProbeTargets::new(device);
        let frame_group = frame_group(
            device,
            &l.frame,
            &FrameBindings {
                buffer: &frame_buffer,
                shadow: &shadow_view,
                shadow_sampler: &shadow_sampler,
                sky: &sky.view,
                sampler: &material_sampler,
                ao: ssao.view(),
                probes: &probe_targets.array,
            },
        );
        let capture = Capture::new(device, &l);
        let pbr = |kind| pbr_pipeline(device, &[&l.frame, &l.object, &l.material], kind, 1);
        Self {
            opaque_pipeline: pbr(PbrKind::Opaque),
            double_pipeline: pbr(PbrKind::DoubleSided),
            blend_pipeline: pbr(PbrKind::Blend),
            sky_pipeline: sky_pipeline(device, &l.frame, 1),
            shadow_pipeline: depth_pipeline(device, &[&l.shadow, &l.object], false),
            prepass_pipeline: depth_pipeline(device, &[&l.shadow, &l.object], true),
            samples: 1,
            msaa_color: None,
            ssao,
            decals: crate::decal::Decals::new(device, &l.frame),
            occlusion: crate::occlusion::Occlusion::new(device),
            water_fog: crate::water::WaterFog::new(device, &l.frame),
            taa: crate::taa::Taa::new(device),
            probe_targets,
            capture,
            particles: crate::gpu_particles::GpuParticles::new(device),
            hdr_texture: None,
            prepass: false,
            frame_ao: (false, (0, 0)),
            tonemap_pipeline: tonemap_pipeline(device, &l.tonemap),
            frame_layout: l.frame,
            frame_buffer,
            frame_group,
            shadow_buffer,
            shadow_group,
            shadow_view,
            shadow_layers,
            shadow_sampler,
            sky,
            material_layout: l.material,
            material_sampler,
            materials: HashMap::new(),
            material_generation: 0,
            flat_normal: solid_texture(device, queue, "flat normal", [128, 128, 255, 255]),
            object_layout: l.object,
            objects,
            instances,
            object_group,
            object_data: Vec::new(),
            instance_data: Vec::new(),
            batches: Vec::new(),
            shadow_batches: Vec::new(),
            stats: Stats3d::default(),
            tonemap_layout: l.tonemap,
            tonemap_group: None,
            post: PostResources::new(device),
            hdr: None,
            meshes: HashMap::new(),
            draws: Vec::new(),
            drawn: Vec::new(),
            order: Vec::new(),
            shadows: false,
            shadow_count: 0,
            sky_on: false,
            line_pipeline,
            line_camera,
            line_group,
            line_buffer,
            line_data: Vec::new(),
            line_vertices: 0,
        }
    }

    fn ensure_targets(&mut self, device: &wgpu::Device, width: u32, height: u32, samples: u32) {
        if samples != self.samples {
            let layouts = [
                &self.frame_layout,
                &self.object_layout,
                &self.material_layout,
            ];
            self.opaque_pipeline = pbr_pipeline(device, &layouts, PbrKind::Opaque, samples);
            self.double_pipeline = pbr_pipeline(device, &layouts, PbrKind::DoubleSided, samples);
            self.blend_pipeline = pbr_pipeline(device, &layouts, PbrKind::Blend, samples);
            self.sky_pipeline = sky_pipeline(device, &self.frame_layout, samples);
            self.samples = samples;
            self.hdr = None;
        }
        if self
            .hdr
            .as_ref()
            .is_some_and(|(_, _, w, h)| *w == width && *h == height)
        {
            return;
        }
        let size = (width, height);
        let attachment = wgpu::TextureUsages::RENDER_ATTACHMENT;
        let view = |label, format, sample_count| {
            gpu::texture(device, label, size, sample_count, format, attachment)
                .create_view(&wgpu::TextureViewDescriptor::default())
        };
        let hdr_usage =
            attachment | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST;
        let hdr_texture = gpu::texture(device, "hdr color", size, 1, HDR_FORMAT, hdr_usage);
        let hdr = hdr_texture.create_view(&wgpu::TextureViewDescriptor::default());
        self.hdr_texture = Some(hdr_texture);
        self.msaa_color = (samples > 1).then(|| view("hdr msaa", HDR_FORMAT, samples));
        let depth = view("depth", DEPTH_FORMAT, samples);
        self.taa.reset();
        self.tonemap_group = Some(gpu::bind_group(
            device,
            "tonemap",
            &self.tonemap_layout,
            &[
                wgpu::BindingResource::TextureView(&hdr),
                wgpu::BindingResource::TextureView(&self.post.adapted),
                self.post.settings.as_entire_binding(),
            ],
        ));
        self.post.hdr_read = Some(self.post.read_group(device, &hdr));
        self.post.size = (width, height);
        self.hdr = Some((hdr, depth, width, height));
    }

    fn ensure_mesh(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        key: &MeshKey,
        data: Option<&MeshData>,
    ) -> bool {
        if self.meshes.contains_key(key) {
            return true;
        }
        let built;
        let data = match data {
            Some(d) => d,
            None => match key.primitive() {
                Some(d) => {
                    built = d;
                    &built
                }
                None => return false,
            },
        };
        if let Err(error) = data.validate() {
            tracing::warn!(?key, %error, "메시를 그릴 수 없습니다");
            return false;
        }
        let vertices = interleave(data);
        let make = |label, bytes: &[u8], usage| {
            let buffer = gpu::buffer(device, label, (bytes.len() as u64).max(4), usage);
            queue.write_buffer(&buffer, 0, bytes);
            buffer
        };
        let mesh = GpuMesh {
            vertices: make(
                "mesh vertices",
                bytemuck::cast_slice(&vertices),
                wgpu::BufferUsages::VERTEX,
            ),
            indices: make(
                "mesh indices",
                bytemuck::cast_slice(&data.indices),
                wgpu::BufferUsages::INDEX,
            ),
            count: u32::try_from(data.indices.len()).unwrap_or(0),
        };
        evict_older_gltf(&mut self.meshes, key);
        self.meshes.insert(key.clone(), mesh);
        true
    }

    /// 휜 스킨 메시의 정점을 다시 올린다 (크기가 같으면 버퍼를 그대로 쓴다).
    fn update_skinned(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        key: &MeshKey,
        data: &MeshData,
    ) {
        let vertices = interleave(data);
        let bytes: &[u8] = bytemuck::cast_slice(&vertices);
        match self.meshes.get(key) {
            Some(mesh) if mesh.vertices.size() == (bytes.len() as u64).max(4) => {
                queue.write_buffer(&mesh.vertices, 0, bytes);
            }
            _ => {
                self.meshes.remove(key);
                self.ensure_mesh(device, queue, key, Some(data));
            }
        }
    }

    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &Frame3d,
        models: &Assets<GltfModel>,
        uniform: &FrameUniform,
        (width, height): (u32, u32),
    ) -> u32 {
        self.draws.clear();
        self.drawn.clear();
        self.object_data.clear();
        self.line_vertices = 0;
        if !frame.active {
            return 0;
        }
        self.prepare_lines(device, queue, frame, uniform);
        self.ensure_targets(device, width, height, frame.options.msaa.max(1));
        self.prepare_ssao(device, queue, frame, uniform, (width, height));
        self.prepare_probes(queue, frame, uniform);
        let to_world = frame.view.inverse();
        let view = crate::gpu_particles::ParticleView {
            eye: frame.eye,
            dt: frame.dt,
            view_proj: uniform.view_proj,
            right: to_world.transform_vector3(Vec3::X),
            up: to_world.transform_vector3(Vec3::Y),
            exposure: uniform.params[0],
        };
        self.particles
            .prepare(device, queue, &frame.gpu_emitters, &view, self.samples);
        self.collect_draws(device, queue, frame, models);
        self.build_batches(frame, uniform);
        self.upload_objects(device, queue);
        queue.write_buffer(&self.frame_buffer, 0, bytemuck::bytes_of(uniform));
        self.write_shadow_views(queue, uniform);
        self.prepare_post(device, queue, frame);
        self.sky_on = uniform.sky_top[3] > 0.5;
        u32::try_from(self.draws.len()).unwrap_or(u32::MAX)
    }

    /// 프레임 물체를 그릴 순서(불투명 먼저, 반투명은 먼 것부터)로 `draws`에 넣고 메시를 올린다.
    fn collect_draws(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &Frame3d,
        models: &Assets<GltfModel>,
    ) {
        let mut order = std::mem::take(&mut self.order);
        order.clear();
        order.extend(0..frame.objects.len());
        order.sort_by(|a, b| {
            let (a, b) = (&frame.objects[*a], &frame.objects[*b]);
            a.blend.cmp(&b.blend).then_with(|| {
                if a.blend {
                    b.depth.total_cmp(&a.depth)
                } else {
                    std::cmp::Ordering::Equal
                }
            })
        });
        for &index in &order {
            let object = &frame.objects[index];
            let gltf = match &object.mesh {
                MeshKey::Gltf(asset, _, mesh, primitive) => models
                    .get(AssetId(*asset))
                    .and_then(|m| m.meshes.get(*mesh as usize))
                    .and_then(|p| p.get(*primitive as usize))
                    .map(|(data, _)| data),
                _ => None,
            };
            if let Some(data) = &object.skinned {
                self.update_skinned(device, queue, &object.mesh, data);
            }
            let gltf = gltf.or(object.generated.as_deref());
            if !self.ensure_mesh(device, queue, &object.mesh, gltf) {
                continue;
            }
            self.object_data.push(object.uniform);
            self.drawn.push(index);
            self.draws.push(Draw {
                mesh: object.mesh.clone(),
                material: object.textures,
                blend: object.blend,
                double_sided: object.double_sided,
            });
        }
        self.order = order;
        let skinned: HashSet<&MeshKey> = frame
            .objects
            .iter()
            .filter(|o| o.skinned.is_some())
            .map(|o| &o.mesh)
            .collect();
        self.meshes
            .retain(|k, _| !matches!(k, MeshKey::Skinned(_)) || skinned.contains(k));
    }

    /// 물체·인스턴스 버퍼를 (모자라면 키워서) 올린다.
    fn upload_objects(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        let needed = OBJECT_STRIDE * self.object_data.len().max(1) as u64;
        let needed_instances = INSTANCE_BYTES * self.instance_data.len().max(1) as u64;
        if self.objects.size() < needed || self.instances.size() < needed_instances {
            if self.objects.size() < needed {
                self.objects = storage_buffer(device, "3d objects", needed.next_power_of_two());
            }
            if self.instances.size() < needed_instances {
                self.instances =
                    storage_buffer(device, "3d instances", needed_instances.next_power_of_two());
            }
            self.object_group =
                object_group(device, &self.object_layout, &self.objects, &self.instances);
        }
        queue.write_buffer(&self.objects, 0, bytemuck::cast_slice(&self.object_data));
        queue.write_buffer(
            &self.instances,
            0,
            bytemuck::cast_slice(&self.instance_data),
        );
    }

    /// 하늘 이미지를 바꾼다 (밉 체인 포함). `None`이면 이미지 없음. 반환: 밉 수.
    pub(crate) fn prepare_sky(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        image: Option<(u64, &engine_asset::Image)>,
    ) -> u32 {
        let key = image.map_or((0, 0), |(id, i)| (id, i.version));
        if key != self.sky.key {
            let (view, mips) = match image {
                Some((_, i)) => upload_mips(
                    device,
                    queue,
                    "sky",
                    (i.width, i.height),
                    &i.rgba,
                    i.settings.srgb,
                ),
                None => (solid_texture(device, queue, "sky none", [255; 4]), 1),
            };
            self.sky = SkyTexture { key, view, mips };
            self.rebuild_frame_group(device);
        }
        self.sky.mips
    }

    /// 그림자 층 행렬과 프리패스 카메라 행렬을 그림자 버퍼에 쓴다.
    fn write_shadow_views(&mut self, queue: &wgpu::Queue, uniform: &FrameUniform) {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "층 수는 0 이상 정수이고 바로 아래에서 층 상한으로 자른다"
        )]
        let layers = uniform.shadow_params[3] as usize;
        queue.write_buffer(
            &self.shadow_buffer,
            SHADOW_STRIDE * SHADOW_LAYERS as u64,
            bytemuck::bytes_of(&uniform.view_proj),
        );
        self.shadow_count = layers.min(SHADOW_LAYERS);
        for (i, mat) in uniform
            .shadow_mats
            .iter()
            .take(self.shadow_count)
            .enumerate()
        {
            queue.write_buffer(
                &self.shadow_buffer,
                SHADOW_STRIDE * i as u64,
                bytemuck::bytes_of(mat),
            );
        }
        self.shadows = self.shadow_count > 0;
    }

    /// 깊이 프리패스가 필요한지 정하고 SSAO 텍스처·설정을 맞춘다.
    fn prepare_ssao(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &Frame3d,
        uniform: &FrameUniform,
        size: (u32, u32),
    ) {
        self.ssao.on = frame.post.ambient_occlusion > 0.0;
        self.prepass = self.ssao.on
            || frame.options.taa
            || frame.options.occlusion
            || !frame.waters.is_empty()
            || frame.volumetric.is_some()
            || !frame.decals.is_empty()
            || (self.samples > 1 && self.line_vertices > 0);
        if self.prepass {
            if self.ssao.ensure(device, size) {
                self.taa.reset();
                self.occlusion.reset();
                self.water_fog.fog.reset();
            }
            self.ssao.prepare(
                queue,
                uniform.view_proj,
                uniform.inv_view_proj,
                frame.post.ao_radius,
                frame.post.ambient_occlusion,
            );
        }
        match self.ssao.depth().filter(|_| frame.options.occlusion) {
            Some(depth) => {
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
                    crate::occlusion::View {
                        projection: Mat4::from_cols_array_2d(&uniform.view_proj),
                        eye: frame.eye,
                        scale: (scale / aspect.max(1e-4), scale),
                    },
                );
            }
            None => self.occlusion.disable(),
        }
        let depth = self.ssao.depth().filter(|_| self.prepass);
        #[expect(
            clippy::cast_possible_truncation,
            reason = "물결 기준점: 4096 m 주기로 접은 값이라 f32로 충분하다"
        )]
        let anchor = (
            frame.eye.x.rem_euclid(WAVE_PERIOD_M) as f32,
            frame.eye.z.rem_euclid(WAVE_PERIOD_M) as f32,
        );
        self.water_fog.water.prepare(
            device,
            queue,
            &frame.waters,
            depth,
            &crate::water::WaterTarget {
                frame_layout: &self.frame_layout,
                samples: self.samples,
                time: frame.time,
                anchor,
            },
        );
        self.water_fog
            .fog
            .prepare(device, queue, frame.volumetric, depth);
        let key = (self.ssao.on, size);
        if key != self.frame_ao {
            self.frame_ao = key;
            self.rebuild_frame_group(device);
        }
        self.decals.prepare(
            device,
            queue,
            &frame.decals,
            self.ssao.depth().filter(|_| self.prepass),
            self.samples,
        );
        if let (Some((hdr, ..)), Some(depth)) = (&self.hdr, self.ssao.depth()) {
            self.taa
                .prepare(device, queue, hdr, depth, uniform.inv_view_proj, size);
        }
    }

    fn rebuild_frame_group(&mut self, device: &wgpu::Device) {
        let main = FrameBindings {
            buffer: &self.frame_buffer,
            shadow: &self.shadow_view,
            shadow_sampler: &self.shadow_sampler,
            sky: &self.sky.view,
            sampler: &self.material_sampler,
            ao: self.ssao.view(),
            probes: &self.probe_targets.array,
        };
        self.frame_group = frame_group(device, &self.frame_layout, &main);
        self.capture.groups = self
            .capture
            .buffers
            .iter()
            .map(|buffer| {
                let face = FrameBindings {
                    buffer,
                    probes: &self.probe_targets.dummy,
                    ..main
                };
                frame_group(device, &self.frame_layout, &face)
            })
            .collect();
    }

    /// 다시 구울 프로브를 하나 골라 면 여섯의 프레임 값을 쓴다 (한 프레임에 하나).
    fn prepare_probes(&mut self, queue: &wgpu::Queue, frame: &Frame3d, uniform: &FrameUniform) {
        self.capture.slot = None;
        for (slot, probe) in frame.probes.iter().enumerate().take(crate::probe::PROBES) {
            if self.capture.baked[slot] == Some(probe.key) {
                continue;
            }
            for (face, buffer) in self.capture.buffers.iter().enumerate() {
                let mut u = *uniform;
                let m = crate::probe::face_view_proj(face, probe.position);
                u.view_proj = m.to_cols_array_2d();
                u.inv_view_proj = m.inverse().to_cols_array_2d();
                u.params[0] = 1.0;
                u.probes = [[0.0; 4]; 8];
                queue.write_buffer(buffer, 0, bytemuck::bytes_of(&u));
            }
            self.capture.baked[slot] = Some(probe.key);
            self.capture.slot = Some(slot);
            self.capture.bakes += 1;
            break;
        }
    }

    /// 프로브 굽기 그리기 수 (이번 프레임에 굽지 않으면 0).
    pub(crate) fn probe_draws(&self) -> u32 {
        if self.capture.slot.is_some() {
            u32::try_from(CUBE_FACES * (self.capture.batches.len() + 1)).unwrap_or(u32::MAX)
        } else {
            0
        }
    }

    /// 프로브 하나를 굽는다: 면 여섯에 불투명·하늘을 그리고 밉을 만든다.
    pub(crate) fn draw_probe(&self, encoder: &mut wgpu::CommandEncoder) {
        let Some(slot) = self.capture.slot else {
            return;
        };
        for face in 0..CUBE_FACES {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("probe3d pass"),
                color_attachments: &[Some(gpu::color_attachment(
                    self.probe_targets.face(slot, face),
                    wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                ))],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.probe_targets.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            let Some(group) = self.capture.groups.get(face) else {
                continue;
            };
            pass.set_bind_group(0, group, &[]);
            pass.set_bind_group(1, &self.object_group, &[]);
            pass.set_pipeline(&self.capture.pbr);
            for batch in &self.capture.batches {
                let (Some(mesh), Some(material)) = (
                    self.meshes.get(&batch.mesh),
                    self.materials.get(&batch.material),
                ) else {
                    continue;
                };
                pass.set_bind_group(2, material, &[]);
                pass.set_vertex_buffer(0, mesh.vertices.slice(..));
                pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..mesh.count, 0, batch.first..batch.first + batch.count);
            }
            if self.sky_on {
                pass.set_pipeline(&self.capture.sky);
                pass.set_bind_group(0, group, &[]);
                pass.draw(0..3, 0..1);
            }
        }
        self.probe_targets.build_mips(encoder, slot);
    }

    /// 깊이 프리패스 그리기 수 (안 그리면 0).
    pub(crate) fn prepass_draws(&self) -> u32 {
        if self.prepass {
            u32::try_from(
                self.batches
                    .iter()
                    .filter(|b| b.kind == PbrKind::Opaque)
                    .count(),
            )
            .unwrap_or(u32::MAX)
            .max(1)
        } else {
            0
        }
    }

    /// SSAO 그리기 수 (차폐 + 흐림, 꺼져 있으면 0).
    pub(crate) fn ssao_draws(&self) -> u32 {
        self.ssao.draws()
    }

    /// 불투명 물체 깊이만 프리패스 텍스처에 (SSAO·MSAA 디버그 선이 읽음).
    pub(crate) fn draw_prepass(&self, encoder: &mut wgpu::CommandEncoder) {
        let Some(depth) = self.ssao.depth().filter(|_| self.prepass) else {
            return;
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("depth3d pass"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_pipeline(&self.prepass_pipeline);
        let offset = u32::try_from(SHADOW_STRIDE * SHADOW_LAYERS as u64).unwrap_or(0);
        pass.set_bind_group(0, &self.shadow_group, &[offset]);
        pass.set_bind_group(1, &self.object_group, &[]);
        for batch in self.batches.iter().filter(|b| b.kind == PbrKind::Opaque) {
            let Some(mesh) = self.meshes.get(&batch.mesh) else {
                continue;
            };
            pass.set_vertex_buffer(0, mesh.vertices.slice(..));
            pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..mesh.count, 0, batch.first..batch.first + batch.count);
        }
    }

    pub(crate) fn draw_ssao(&self, encoder: &mut wgpu::CommandEncoder) {
        if self.prepass {
            self.ssao.draw(encoder);
        }
    }

    /// 데칼 이미지 번호들 (텍스처를 올려야 할 것).
    pub(crate) fn decal_images(&self) -> &[u64] {
        self.decals.image_keys()
    }

    /// 데칼 이미지 바인드 그룹을 만든다.
    pub(crate) fn prepare_decal_images<'a>(
        &mut self,
        device: &wgpu::Device,
        generation: u64,
        view: impl Fn(u64) -> Option<&'a wgpu::TextureView>,
        white: &wgpu::TextureView,
    ) {
        self.decals
            .prepare_images(device, generation, &self.material_sampler, view, white);
    }

    /// 그릴 머티리얼의 바인드 그룹을 만든다 (`generation`이 바뀌면 = 텍스처를 다시 올렸으면 비운다).
    pub(crate) fn prepare_materials<'a>(
        &mut self,
        device: &wgpu::Device,
        generation: u64,
        view: impl Fn(u64) -> Option<&'a wgpu::TextureView>,
        white: &wgpu::TextureView,
    ) {
        if generation != self.material_generation {
            self.materials.clear();
            self.material_generation = generation;
        }
        for draw in &self.draws {
            if self.materials.contains_key(&draw.material) {
                continue;
            }
            let pick = |slot: usize| {
                let fallback = if slot == 2 { &self.flat_normal } else { white };
                match draw.material[slot] {
                    0 => fallback,
                    key => view(key).unwrap_or(fallback),
                }
            };
            let mut resources: Vec<wgpu::BindingResource<'_>> = (0..draw.material.len())
                .map(|slot| wgpu::BindingResource::TextureView(pick(slot)))
                .collect();
            resources.push(wgpu::BindingResource::Sampler(&self.material_sampler));
            let group = gpu::bind_group(device, "3d material", &self.material_layout, &resources);
            self.materials.insert(draw.material, group);
        }
    }

    fn prepare_lines(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &Frame3d,
        uniform: &FrameUniform,
    ) {
        self.line_data.clear();
        for (from, to, color) in &frame.lines {
            for point in [from, to] {
                self.line_data
                    .extend_from_slice(&[point.x, point.y, point.z]);
                self.line_data.extend_from_slice(color);
            }
        }
        self.line_vertices = u32::try_from(self.line_data.len() / LINE3_FLOATS).unwrap_or(0);
        if self.line_vertices == 0 {
            return;
        }
        let bytes: &[u8] = bytemuck::cast_slice(&self.line_data);
        if self.line_buffer.size() < bytes.len() as u64 {
            self.line_buffer = gpu::buffer(
                device,
                "debug3d lines",
                (bytes.len() as u64).next_power_of_two(),
                wgpu::BufferUsages::VERTEX,
            );
        }
        queue.write_buffer(&self.line_buffer, 0, bytes);
        queue.write_buffer(&self.line_camera, 0, bytemuck::bytes_of(&uniform.view_proj));
    }

    pub(crate) fn draw_lines(&self, encoder: &mut wgpu::CommandEncoder, main: &wgpu::TextureView) {
        let Some((_, main_depth, ..)) = &self.hdr else {
            return;
        };
        if self.line_vertices == 0 {
            return;
        }
        let depth = if self.samples > 1 {
            let Some(d) = self.ssao.depth() else {
                return;
            };
            d
        } else {
            main_depth
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("debug3d pass"),
            color_attachments: &[Some(gpu::color_attachment(main, wgpu::LoadOp::Load))],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            ..Default::default()
        });
        pass.set_pipeline(&self.line_pipeline);
        pass.set_bind_group(0, &self.line_group, &[]);
        pass.set_vertex_buffer(0, self.line_buffer.slice(..));
        pass.draw(0..self.line_vertices, 0..1);
    }

    /// 보이는 물체만 패스별 인스턴스 목록에 넣고 (메시·머티리얼·파이프라인) 묶음을 만든다.
    /// 절두체 안이고 가려지지 않은 그리기 번호와, 절두체 안 물체 수.
    fn visible(&self, frame: &Frame3d, camera: &[glam::Vec4; 6]) -> (Vec<usize>, usize) {
        let sphere = |i: usize| frame.objects[self.drawn[i]].bounds;
        let tiles = self
            .occlusion
            .tiles
            .as_ref()
            .filter(|_| frame.options.occlusion);
        let mut in_view = 0;
        let visible = (0..self.draws.len())
            .filter(|&i| inside(camera, sphere(i)))
            .inspect(|_| in_view += 1)
            .filter(|&i| !tiles.is_some_and(|t| t.hides(sphere(i), frame.eye)))
            .collect();
        (visible, in_view)
    }

    fn build_batches(&mut self, frame: &Frame3d, uniform: &FrameUniform) {
        self.instance_data.clear();
        self.batches.clear();
        let camera = frustum(Mat4::from_cols_array_2d(&uniform.view_proj));
        let sphere = |i: usize| frame.objects[self.drawn[i]].bounds;
        let (mut visible, in_view) = self.visible(frame, &camera);
        let occluded = in_view - visible.len();
        let kind = |d: &Draw| {
            if d.blend {
                PbrKind::Blend
            } else if d.double_sided {
                PbrKind::DoubleSided
            } else {
                PbrKind::Opaque
            }
        };
        let keys: Vec<(bool, u8, u64, MaterialKey, usize)> = self
            .draws
            .iter()
            .enumerate()
            .map(|(i, d)| {
                let order = if d.blend { i } else { 0 };
                (
                    d.blend,
                    kind(d) as u8,
                    mesh_hash(&d.mesh),
                    d.material,
                    order,
                )
            })
            .collect();
        visible.sort_by_key(|&i| keys[i]);
        let mut triangles = 0u64;
        let mut batches = Vec::new();
        for &i in &visible {
            let d = &self.draws[i];
            triangles += self
                .meshes
                .get(&d.mesh)
                .map_or(0, |m| u64::from(m.count / 3));
            push_instance(
                &mut batches,
                &mut self.instance_data,
                (d.mesh.clone(), d.material, kind(d)),
                i,
            );
        }
        self.batches = batches;
        self.capture.batches.clear();
        if self.capture.slot.is_some() {
            let mut all: Vec<usize> = (0..self.draws.len())
                .filter(|&i| !self.draws[i].blend)
                .collect();
            all.sort_by_key(|&i| keys[i]);
            let mut batches = Vec::new();
            for i in all {
                let d = &self.draws[i];
                push_instance(
                    &mut batches,
                    &mut self.instance_data,
                    (d.mesh.clone(), d.material, PbrKind::DoubleSided),
                    i,
                );
            }
            self.capture.batches = batches;
        }
        self.shadow_batches.clear();
        let mut shadow_instances = 0;
        for layer in uniform.shadow_mats.iter().take(self.shadow_count) {
            let planes = frustum(Mat4::from_cols_array_2d(layer));
            let mut casters: Vec<usize> = (0..self.draws.len())
                .filter(|&i| !self.draws[i].blend && inside(&planes, sphere(i)))
                .collect();
            casters.sort_by_key(|&i| keys[i].2);
            let mut batches = Vec::new();
            for i in casters {
                shadow_instances += 1;
                push_instance(
                    &mut batches,
                    &mut self.instance_data,
                    (self.draws[i].mesh.clone(), [0; 5], PbrKind::Opaque),
                    i,
                );
            }
            self.shadow_batches.push(batches);
        }
        self.stats = Stats3d {
            objects: u32::try_from(self.draws.len()).unwrap_or(u32::MAX),
            culled: u32::try_from(self.draws.len() - in_view).unwrap_or(u32::MAX),
            occluded: u32::try_from(occluded).unwrap_or(u32::MAX),
            batches: u32::try_from(self.batches.len()).unwrap_or(u32::MAX),
            triangles,
            shadow_batches: u32::try_from(self.shadow_batches.iter().map(Vec::len).sum::<usize>())
                .unwrap_or(u32::MAX),
            shadow_instances,
            lod: frame.lod,
        };
    }

    pub(crate) fn draw_shadow(&self, encoder: &mut wgpu::CommandEncoder) {
        for (layer, batches) in self
            .shadow_batches
            .iter()
            .enumerate()
            .take(self.shadow_count)
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("shadow pass"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.shadow_layers[layer],
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                ..Default::default()
            });
            pass.set_pipeline(&self.shadow_pipeline);
            let offset = u32::try_from(SHADOW_STRIDE * layer as u64).unwrap_or(0);
            pass.set_bind_group(0, &self.shadow_group, &[offset]);
            pass.set_bind_group(1, &self.object_group, &[]);
            for batch in batches {
                let Some(mesh) = self.meshes.get(&batch.mesh) else {
                    continue;
                };
                pass.set_vertex_buffer(0, mesh.vertices.slice(..));
                pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..mesh.count, 0, batch.first..batch.first + batch.count);
            }
        }
    }

    /// 데칼이 있으면 불투명 → 데칼 → 반투명 세 패스로 나눈다.
    fn split(&self) -> bool {
        self.decals.count() > 0
    }

    /// 불투명 패스 (데칼이 없으면 반투명까지 한 번에).
    pub(crate) fn draw_opaque(&self, encoder: &mut wgpu::CommandEncoder) {
        let phase = if self.split() {
            Phase::Opaque
        } else {
            Phase::All
        };
        self.color_pass(encoder, phase);
    }

    /// 데칼 패스 (데칼이 없으면 아무것도 안 함).
    pub(crate) fn draw_decals(&self, encoder: &mut wgpu::CommandEncoder) {
        let Some((hdr, ..)) = &self.hdr else {
            return;
        };
        if self.split() {
            let target = self.msaa_color.as_ref().unwrap_or(hdr);
            self.decals.draw(encoder, target, &self.frame_group);
        }
    }

    /// 반투명 패스 (데칼로 나뉘었을 때만, MSAA면 여기서 해상).
    pub(crate) fn draw_transparent(&self, encoder: &mut wgpu::CommandEncoder) {
        if self.split() {
            self.color_pass(encoder, Phase::Transparent);
        }
    }

    /// 물 개수 (깊이 프리패스가 필요하다).
    pub(crate) fn water_draws(&self) -> u32 {
        self.water_fog.water.count()
    }

    /// 체적 안개 그리기 수 (꺼져 있으면 0).
    pub(crate) fn volumetric_draws(&self) -> u32 {
        self.water_fog.fog.draws()
    }

    /// 체적 안개: 해상된 HDR에 흩어진 빛을 더한다.
    pub(crate) fn draw_volumetric(&self, encoder: &mut wgpu::CommandEncoder) {
        if let Some((hdr, ..)) = &self.hdr {
            self.water_fog.fog.draw(encoder, hdr, &self.frame_group);
        }
    }

    /// 가림 컬링용 타일 깊이를 만드는 그리기 수 (꺼져 있으면 0).
    pub(crate) fn occlusion_draws(&self) -> u32 {
        self.occlusion.draws()
    }

    /// 깊이 프리패스 뒤: 타일 깊이를 만들어 읽기 버퍼로 복사한다.
    pub(crate) fn draw_occlusion(&self, encoder: &mut wgpu::CommandEncoder) {
        self.occlusion.draw(encoder);
    }

    /// 제출한 뒤: 가림 컬링 읽기를 시작한다.
    pub(crate) fn after_submit(&self) {
        self.occlusion.after_submit();
    }

    /// TAA가 켜져 있으면 이번 프레임 투영을 흔든다 (`prepare` 전에).
    pub(crate) fn jitter(&mut self, frame: &Frame3d, uniform: &mut FrameUniform, size: (u32, u32)) {
        self.taa.jitter(
            frame.options.taa && frame.active,
            frame.eye,
            &mut uniform.view_proj,
            &mut uniform.inv_view_proj,
            size,
        );
    }

    /// TAA 그리기 수 (섞기 + 복사).
    pub(crate) fn taa_draws(&self) -> u32 {
        self.taa.draws()
    }

    /// TAA: 이전 결과와 섞어 HDR에 되쓴다.
    pub(crate) fn draw_taa(&self, encoder: &mut wgpu::CommandEncoder) {
        if let Some(hdr) = &self.hdr_texture {
            self.taa.draw(encoder, hdr);
        }
    }

    /// 데칼 그리기 수.
    pub(crate) fn decal_draws(&self) -> u32 {
        self.decals.count()
    }

    /// 반투명 패스 그리기 수 (나뉘지 않으면 0, 나뉘면 해상 때문에 최소 1).
    pub(crate) fn transparent_draws(&self) -> u32 {
        if self.split() {
            u32::try_from(
                self.batches
                    .iter()
                    .filter(|b| b.kind == PbrKind::Blend)
                    .count(),
            )
            .unwrap_or(u32::MAX)
            .max(1)
        } else {
            0
        }
    }

    fn color_pass(&self, encoder: &mut wgpu::CommandEncoder, phase: Phase) {
        let Some((hdr, depth, ..)) = &self.hdr else {
            return;
        };
        let msaa = self.msaa_color.as_ref();
        let resolve = phase != Phase::Opaque && msaa.is_some();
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
                    store: if resolve {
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
                        || (self.line_vertices > 0 && self.samples == 1)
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
        pass.set_bind_group(0, &self.frame_group, &[]);
        pass.set_bind_group(1, &self.object_group, &[]);
        let mut sky_drawn = phase == Phase::Transparent;
        for batch in &self.batches {
            let blend = batch.kind == PbrKind::Blend;
            if (phase == Phase::Opaque && blend) || (phase == Phase::Transparent && !blend) {
                continue;
            }
            let (Some(mesh), Some(material)) = (
                self.meshes.get(&batch.mesh),
                self.materials.get(&batch.material),
            ) else {
                continue;
            };
            if blend && !sky_drawn {
                self.draw_sky(&mut pass);
                pass.set_bind_group(1, &self.object_group, &[]);
                sky_drawn = true;
            }
            pass.set_pipeline(match batch.kind {
                PbrKind::Blend => &self.blend_pipeline,
                PbrKind::DoubleSided => &self.double_pipeline,
                PbrKind::Opaque => &self.opaque_pipeline,
            });
            pass.set_bind_group(2, material, &[]);
            pass.set_vertex_buffer(0, mesh.vertices.slice(..));
            pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..mesh.count, 0, batch.first..batch.first + batch.count);
        }
        if !sky_drawn {
            self.draw_sky(&mut pass);
        }
        if phase != Phase::Opaque {
            self.water_fog.water.draw(&mut pass, &self.frame_group);
            self.particles.draw(&mut pass);
        }
    }

    /// GPU 파티클 그리기 수 (입자 용량 합).
    pub(crate) fn gpu_draws(&self) -> u32 {
        self.particles.draws()
    }

    /// GPU 파티클 컴퓨트 패스.
    pub(crate) fn simulate_particles(&self, encoder: &mut wgpu::CommandEncoder) {
        self.particles.simulate(encoder);
    }

    /// 블룸·자동 노출·톤매핑 설정을 이번 프레임 값으로.
    fn prepare_post(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, frame: &Frame3d) {
        let p = &frame.post;
        let ev = |e: f32| 2f32.powf(e);
        #[expect(
            clippy::cast_precision_loss,
            reason = "화면 픽셀 수는 f32로 정확히 표현된다"
        )]
        let size = [self.post.size.0 as f32, self.post.size.1 as f32];
        let settings: [f32; POST_FLOATS] = [
            ev(p.exposure_compensation),
            if p.auto_exposure { 1.0 } else { 0.0 },
            ev(p.auto_range[0]),
            ev(p.auto_range[1]),
            p.contrast,
            p.saturation,
            p.temperature,
            p.vignette,
            size[0],
            size[1],
            if frame.options.antialias && !frame.options.taa {
                1.0
            } else {
                0.0
            },
            0.0,
        ];
        queue.write_buffer(&self.post.settings, 0, bytemuck::cast_slice(&settings));
        self.post.auto = p.auto_exposure;
        self.post.blend = f64::from(frame.adapt.clamp(0.0, 1.0));
        let bloom = (p.bloom_intensity > 0.0).then_some((p.bloom_intensity, p.bloom_threshold));
        if let Some((hdr, _, w, h)) = &self.hdr {
            self.post.bloom.prepare(device, queue, hdr, (*w, *h), bloom);
        }
    }

    /// 3D 블룸 그리기 수 (꺼져 있으면 0).
    pub(crate) fn bloom_draws(&self) -> u32 {
        self.post.bloom.draws()
    }

    /// 자동 노출 그리기 수 (꺼져 있으면 0).
    pub(crate) fn exposure_draws(&self) -> u32 {
        if self.post.auto && self.post.hdr_read.is_some() {
            u32::try_from(self.post.levels.len() + 1).unwrap_or(0)
        } else {
            0
        }
    }

    pub(crate) fn draw_bloom(&self, encoder: &mut wgpu::CommandEncoder) {
        if let Some((hdr, ..)) = &self.hdr {
            self.post.bloom.draw(encoder, hdr);
        }
    }

    /// 화면 평균 로그 휘도를 1×1까지 줄이고 적응 텍스처에 천천히 섞는다.
    pub(crate) fn draw_exposure(&self, encoder: &mut wgpu::CommandEncoder) {
        let Some(hdr_read) = &self.post.hdr_read else {
            return;
        };
        let load = wgpu::LoadOp::Load;
        let mut source = hdr_read;
        for (i, (view, read)) in self.post.levels.iter().enumerate() {
            let pipeline = if i == 0 {
                &self.post.first
            } else {
                &self.post.down
            };
            gpu::fullscreen_pass(encoder, "exposure3d pass", view, load, pipeline, source);
            source = read;
        }
        let b = self.post.blend;
        let mut pass = gpu::color_pass(encoder, "exposure3d pass", &self.post.adapted, load);
        pass.set_pipeline(&self.post.adapt);
        pass.set_blend_constant(wgpu::Color {
            r: b,
            g: b,
            b,
            a: b,
        });
        pass.set_bind_group(0, source, &[]);
        pass.draw(0..3, 0..1);
    }

    /// 하늘: 깊이가 비어 있는 곳만 (불투명 뒤, 반투명 앞).
    fn draw_sky(&self, pass: &mut wgpu::RenderPass<'_>) {
        if !self.sky_on {
            return;
        }
        pass.set_pipeline(&self.sky_pipeline);
        pass.set_bind_group(0, &self.frame_group, &[]);
        pass.draw(0..3, 0..1);
    }

    pub(crate) fn draw_tonemap(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        main: &wgpu::TextureView,
        clear: Option<wgpu::Color>,
    ) {
        let Some(group) = &self.tonemap_group else {
            return;
        };
        gpu::fullscreen_pass(
            encoder,
            "tonemap pass",
            main,
            clear.map_or(wgpu::LoadOp::Load, wgpu::LoadOp::Clear),
            &self.tonemap_pipeline,
            group,
        );
    }

    pub(crate) fn describe(&self) -> Vec<(String, String)> {
        let mut out = vec![(
            "shadow_map".to_owned(),
            format!(
                "Depth32Float {SHADOW_SIZE}×{SHADOW_SIZE} × {SHADOW_LAYERS}층 (이번 프레임 {}층)",
                self.shadow_count
            ),
        )];
        if let Some((_, _, w, h)) = &self.hdr {
            out.push((
                "hdr".to_owned(),
                format!("Rgba16Float {w}×{h} (MSAA {}×)", self.samples),
            ));
            let emitters = self.particles.stats();
            out.push((
                "gpu_particles".to_owned(),
                format!(
                    "이미터 {}, 용량 {}, 뿜은 수 {}",
                    emitters.len(),
                    emitters.iter().map(|s| u64::from(s.capacity)).sum::<u64>(),
                    emitters.iter().map(|s| s.emitted).sum::<u64>()
                ),
            ));
            out.push((
                "probes".to_owned(),
                format!(
                    "큐브 배열 {}×{} × {}칸, 밉 {} (구움 {}번, 굽힌 칸 {})",
                    crate::probe::PROBE_SIZE,
                    crate::probe::PROBE_SIZE,
                    crate::probe::PROBES,
                    crate::probe::PROBE_MIPS,
                    self.capture.bakes,
                    self.capture.baked.iter().filter(|b| b.is_some()).count()
                ),
            ));
            if self.prepass {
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
            format!("{}개 GPU에 올라감", self.meshes.len()),
        ));
        let s = self.stats;
        out.push((
            "stats3d".to_owned(),
            format!(
                "물체 {} (컬링 {}, LOD 바꿈 {}, 거리로 뺌 {}, 가림 {}), 그리기 호출 {}, 삼각형 {}, 그림자 그리기 호출 {} (인스턴스 {})",
                s.objects, s.culled, s.lod.0, s.lod.1, s.occluded, s.batches, s.triangles, s.shadow_batches, s.shadow_instances
            ),
        ));
        out.push((
            "materials".to_owned(),
            format!("{}개 바인드 그룹", self.materials.len()),
        ));
        out.push((
            "sky".to_owned(),
            if self.sky_on {
                format!("켬 (이미지 밉 {})", self.sky.mips)
            } else {
                "끔".to_owned()
            },
        ));
        out
    }
}

/// 그림자 비교 샘플러와 머티리얼(반복·밉) 샘플러.
fn samplers(device: &wgpu::Device) -> (wgpu::Sampler, wgpu::Sampler) {
    let shadow = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("shadow sampler"),
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        compare: Some(wgpu::CompareFunction::LessEqual),
        ..Default::default()
    });
    let material = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("3d material sampler"),
        address_mode_u: wgpu::AddressMode::Repeat,
        address_mode_v: wgpu::AddressMode::Repeat,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::MipmapFilterMode::Linear,
        ..Default::default()
    });
    (shadow, material)
}

/// 그림자 깊이 배열과 층마다의 렌더 대상 뷰.
fn shadow_textures(device: &wgpu::Device) -> (wgpu::TextureView, Vec<wgpu::TextureView>) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("shadow layers"),
        size: wgpu::Extent3d {
            width: SHADOW_SIZE,
            height: SHADOW_SIZE,
            depth_or_array_layers: u32::try_from(SHADOW_LAYERS).unwrap_or(1),
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: DEPTH_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let array = texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    });
    let layers = (0..SHADOW_LAYERS)
        .map(|i| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2),
                base_array_layer: u32::try_from(i).unwrap_or(0),
                array_layer_count: Some(1),
                ..Default::default()
            })
        })
        .collect();
    (array, layers)
}

/// 그림자 층·프리패스 카메라 행렬 (동적 오프셋으로 행렬 하나를 고른다).
fn shadow_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    buffer: &wgpu::Buffer,
) -> wgpu::BindGroup {
    let matrix = wgpu::BindingResource::Buffer(wgpu::BufferBinding {
        buffer,
        offset: 0,
        size: wgpu::BufferSize::new(MAT4_BYTES),
    });
    gpu::bind_group(device, "shadow layers", layout, &[matrix])
}

/// 프레임 바인드 그룹이 묶는 자원.
#[derive(Clone, Copy)]
struct FrameBindings<'a> {
    buffer: &'a wgpu::Buffer,
    shadow: &'a wgpu::TextureView,
    shadow_sampler: &'a wgpu::Sampler,
    sky: &'a wgpu::TextureView,
    /// 하늘·프로브를 읽는 샘플러
    sampler: &'a wgpu::Sampler,
    ao: &'a wgpu::TextureView,
    probes: &'a wgpu::TextureView,
}

fn frame_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    b: &FrameBindings<'_>,
) -> wgpu::BindGroup {
    gpu::bind_group(
        device,
        "3d frame",
        layout,
        &[
            b.buffer.as_entire_binding(),
            wgpu::BindingResource::TextureView(b.shadow),
            wgpu::BindingResource::Sampler(b.shadow_sampler),
            wgpu::BindingResource::TextureView(b.sky),
            wgpu::BindingResource::Sampler(b.sampler),
            wgpu::BindingResource::TextureView(b.ao),
            wgpu::BindingResource::TextureView(b.probes),
        ],
    )
}

fn mesh_hash(mesh: &MeshKey) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    mesh.hash(&mut h);
    h.finish()
}

impl PostResources {
    fn new(device: &wgpu::Device) -> Self {
        let layout = gpu::layout(
            device,
            "exposure3d",
            &[gpu::texture_entry(0, gpu::UNFILTERABLE)],
        );
        let module = gpu::shader(
            device,
            "exposure3d",
            &[shaders::FULLSCREEN_VS, shaders::EXPOSURE3D],
        );
        let make = |entry: &str, blend: Option<wgpu::BlendState>| {
            let target = gpu::color_target(HDR_FORMAT, blend);
            gpu::fullscreen_pipeline(device, entry, &[&layout], &module, entry, target)
        };
        let constant = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::Constant,
            dst_factor: wgpu::BlendFactor::OneMinusConstant,
            operation: wgpu::BlendOperation::Add,
        };
        let target =
            |size: u32, label: &str| gpu::target_view(device, label, (size, size), HDR_FORMAT);
        let mut out = Self {
            bloom: crate::bloom::Bloom::new(device, HDR_FORMAT),
            first: make("fs_first", None),
            down: make("fs_down", None),
            adapt: make(
                "fs_adapt",
                Some(wgpu::BlendState {
                    color: constant,
                    alpha: constant,
                }),
            ),
            levels: Vec::new(),
            adapted: target(1, "exposure adapted"),
            settings: gpu::uniform_for::<[f32; POST_FLOATS]>(device, "tonemap settings"),
            hdr_read: None,
            auto: false,
            blend: 1.0,
            size: (1, 1),
            layout,
        };
        for size in EXPOSURE_LEVELS {
            let view = target(size, "exposure level");
            let read = out.read_group(device, &view);
            out.levels.push((view, read));
        }
        out
    }

    fn read_group(&self, device: &wgpu::Device, view: &wgpu::TextureView) -> wgpu::BindGroup {
        let resources = [wgpu::BindingResource::TextureView(view)];
        gpu::bind_group(device, "exposure3d read", &self.layout, &resources)
    }
}

/// 인스턴스 하나를 목록에 넣는다 (바로 앞 묶음과 열쇠가 같으면 이어 붙인다).
fn push_instance(
    batches: &mut Vec<Batch>,
    instances: &mut Vec<u32>,
    (mesh, material, kind): (MeshKey, MaterialKey, PbrKind),
    object: usize,
) {
    let at = u32::try_from(instances.len()).unwrap_or(u32::MAX);
    instances.push(u32::try_from(object).unwrap_or(u32::MAX));
    match batches.last_mut() {
        Some(b)
            if b.mesh == mesh
                && b.material == material
                && b.kind == kind
                && b.first + b.count == at =>
        {
            b.count += 1;
        }
        _ => batches.push(Batch {
            mesh,
            material,
            kind,
            first: at,
            count: 1,
        }),
    }
}

/// 투영 행렬의 절두체 평면 여섯 (xyz = 안쪽 법선, w = 거리). 깊이 0..1 (reverse-Z도 같은 식).
fn frustum(m: Mat4) -> [glam::Vec4; 6] {
    let row = |i: usize| m.row(i);
    [
        row(3) + row(0),
        row(3) - row(0),
        row(3) + row(1),
        row(3) - row(1),
        row(2),
        row(3) - row(2),
    ]
}

/// 구(xyz 가운데, w 반지름)가 절두체에 걸치는가. 반지름이 음수면 늘 그린다.
fn inside(planes: &[glam::Vec4; 6], sphere: [f32; 4]) -> bool {
    if sphere[3] < 0.0 {
        return true;
    }
    let c = Vec3::new(sphere[0], sphere[1], sphere[2]);
    planes.iter().all(|p| {
        let n = p.truncate();
        let len = n.length();
        len <= 1e-9 || n.dot(c) + p.w >= -sphere[3] * len
    })
}

/// 해 그림자의 법선 바이어스 (m, 캐스케이드마다 배).
const SUN_BIAS: f32 = 0.03;

/// 카메라 앞 `near`..`far` 조각을 감싸는 해 시점 직교 투영 (텍셀 단위로 맞춰 흔들림 방지).
fn cascade(frame: &Frame3d, aspect: f32, toward: Vec3, (near, far): (f32, f32)) -> Mat4 {
    use glam::camera::rh::proj::directx::orthographic;
    use glam::camera::rh::view::look_at_mat4;
    let inverse = frame.view.inverse();
    let ty = (frame.fov * 0.5).tan();
    let tx = ty * aspect;
    let mut corners = Vec::with_capacity(8);
    for d in [near, far] {
        for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
            corners.push(inverse.transform_point3(Vec3::new(sx * tx * d, sy * ty * d, -d)));
        }
    }
    let center = corners.iter().copied().sum::<Vec3>() / 8.0;
    let radius = corners
        .iter()
        .map(|c| c.distance(center))
        .fold(0.0, f32::max)
        .ceil();
    let up = if toward.y.abs() > 0.99 {
        Vec3::Z
    } else {
        Vec3::Y
    };
    let depth = radius * 2.0 + 100.0;
    let view = look_at_mat4(center + toward * (radius + 100.0), center, up);
    #[expect(
        clippy::cast_precision_loss,
        reason = "그림자 맵 한 변(1024)은 f32로 정확히 표현된다"
    )]
    let texel = radius * 2.0 / SHADOW_SIZE as f32;
    let origin = view.transform_point3(Vec3::ZERO);
    let snapped = (origin / texel).round() * texel;
    orthographic(-radius, radius, -radius, radius, 0.0, depth)
        * Mat4::from_translation(snapped - origin)
        * view
}

/// 점·스폿 빛의 그림자 투영 (스폿 1개, 점광원은 +X −X +Y −Y +Z −Z 6개).
fn local_shadow_mats(pos: Vec3, dir: Vec3, outer: Option<f32>, range: f32) -> Vec<Mat4> {
    use glam::camera::rh::proj::directx::perspective;
    use glam::camera::rh::view::look_at_mat4;
    let near = 0.05;
    if let Some(angle) = outer {
        let up = if dir.y.abs() > 0.99 { Vec3::Z } else { Vec3::Y };
        let fov = (angle * 2.0 + 0.1).clamp(0.1, 3.0);
        return vec![perspective(fov, 1.0, near, range) * look_at_mat4(pos, pos + dir, up)];
    }
    [
        (Vec3::X, Vec3::NEG_Y),
        (Vec3::NEG_X, Vec3::NEG_Y),
        (Vec3::Y, Vec3::Z),
        (Vec3::NEG_Y, Vec3::NEG_Z),
        (Vec3::Z, Vec3::NEG_Y),
        (Vec3::NEG_Z, Vec3::NEG_Y),
    ]
    .into_iter()
    .map(|(face, up)| {
        perspective(std::f32::consts::FRAC_PI_2 + 0.02, 1.0, near, range)
            * look_at_mat4(pos, pos + face, up)
    })
    .collect()
}

/// 빛·그림자 층·하늘·안개를 프레임 유니폼에.
pub(crate) fn frame_uniform(frame: &Frame3d, aspect: f32) -> FrameUniform {
    use glam::camera::rh::proj::directx::perspective_infinite_reverse;
    let aspect = aspect.max(1e-4);
    let proj = perspective_infinite_reverse(frame.fov.max(0.01), aspect, frame.near.max(1e-4));
    let mut uniform = FrameUniform::zeroed();
    let view_proj = proj * frame.view;
    uniform.view_proj = view_proj.to_cols_array_2d();
    uniform.inv_view_proj = view_proj.inverse().to_cols_array_2d();
    uniform.ambient = frame.ambient.extend(0.0).to_array();
    uniform.forward = frame
        .view
        .inverse()
        .transform_vector3(Vec3::NEG_Z)
        .extend(0.0)
        .to_array();
    let mut layers: Vec<Mat4> = Vec::new();
    if let Some((toward, _, true)) = frame.suns.first() {
        let mut near = frame.near.max(0.05);
        for (i, far) in CASCADE_SPLITS.into_iter().enumerate() {
            layers.push(cascade(frame, aspect, *toward, (near, far)));
            uniform.cascade_splits[i] = far;
            near = far;
        }
    }
    let cascades = layers.len();
    for (i, (toward, color, _)) in frame.suns.iter().take(4).enumerate() {
        uniform.dir_dirs[i] = toward.extend(0.0).to_array();
        uniform.dir_colors[i] = color.extend(0.0).to_array();
    }
    for (i, local) in frame.locals.iter().take(16).enumerate() {
        let mut shadow_layer = -1.0;
        if local.shadows {
            let mats =
                local_shadow_mats(local.pos, local.dir, local.cone.map(|c| c.1), local.range);
            if layers.len() + mats.len() <= SHADOW_LAYERS {
                #[expect(
                    clippy::cast_precision_loss,
                    reason = "층 번호는 층 상한(12) 미만이라 f32로 정확히 표현된다"
                )]
                let first = layers.len() as f32;
                shadow_layer = first;
                layers.extend(mats);
            }
        }
        let (cos_inner, cos_outer) = local
            .cone
            .map_or((1.0, -2.0), |(inner, outer)| (inner.cos(), outer.cos()));
        uniform.locals[i] = LocalUniform {
            pos_range: local.pos.extend(local.range).to_array(),
            color: local.color.extend(0.0).to_array(),
            dir_cos: local.dir.extend(cos_outer).to_array(),
            extra: [cos_inner, shadow_layer, 0.03, 0.0],
        };
    }
    #[expect(
        clippy::cast_precision_loss,
        reason = "광원·층 수는 상한(16·12) 이하라 f32로 정확히 표현된다"
    )]
    let counts = [
        frame.suns.len().min(4) as f32,
        frame.locals.len().min(16) as f32,
        cascades as f32,
        layers.len() as f32,
    ];
    uniform.params = [frame.exposure, counts[0], counts[1], counts[2]];
    for (i, m) in layers.iter().enumerate() {
        uniform.shadow_mats[i] = m.to_cols_array_2d();
    }
    #[expect(
        clippy::cast_precision_loss,
        reason = "그림자 맵 한 변(1024)은 f32로 정확히 표현된다"
    )]
    let texel = 1.0 / SHADOW_SIZE as f32;
    uniform.shadow_params = [
        if cascades > 0 { 1.0 } else { 0.0 },
        SUN_BIAS,
        texel,
        counts[3],
    ];
    environment(frame, &mut uniform);
    uniform
}

/// 하늘·안개·차폐·반사 프로브 값을 프레임 유니폼에.
fn environment(frame: &Frame3d, uniform: &mut FrameUniform) {
    if let Some(sky) = &frame.sky {
        uniform.sky_top = sky.top.extend(1.0).to_array();
        uniform.sky_horizon = sky.horizon.extend(0.0).to_array();
        uniform.sky_bottom = sky.bottom.extend(0.0).to_array();
        uniform.sky_info = [
            if sky.image == 0 { 0.0 } else { 1.0 },
            sky.brightness,
            sky.mips,
            sky.lighting,
        ];
    }
    if let Some(fog) = &frame.fog {
        uniform.fog = fog.color.extend(fog.density).to_array();
        uniform.fog_params = [fog.falloff, fog.start, fog.camera_y, 1.0];
    }
    if frame.post.ambient_occlusion > 0.0 {
        uniform.ao_params[0] = frame.post.ao_direct.clamp(0.0, 1.0);
    }
    for (i, p) in frame.probes.iter().take(crate::probe::PROBES).enumerate() {
        uniform.probes[i * 2] = p.position.extend(p.intensity).to_array();
        uniform.probes[i * 2 + 1] = p.extent.extend(PROBE_ON + p.diffuse).to_array();
    }
}

fn evict_older_gltf<V>(meshes: &mut HashMap<MeshKey, V>, key: &MeshKey) {
    match *key {
        MeshKey::Gltf(asset, version, ..) => {
            meshes.retain(
                |k, _| !matches!(*k, MeshKey::Gltf(a, v, ..) if a == asset && v != version),
            );
        }
        MeshKey::Generated(id, version) => {
            meshes
                .retain(|k, _| !matches!(*k, MeshKey::Generated(i, v) if i == id && v != version));
        }
        _ => {}
    }
}

/// 위치·법선·텍스처 좌표·탄젠트를 정점 하나씩 이어 붙인다.
fn interleave(data: &MeshData) -> Vec<f32> {
    let tangents = data.tangents_or_computed();
    let mut vertices: Vec<f32> = Vec::with_capacity(data.vertex_count() * VERTEX_FLOATS);
    for i in 0..data.vertex_count() {
        vertices.extend_from_slice(&data.positions[i]);
        vertices.extend_from_slice(&data.normals[i]);
        vertices.extend_from_slice(&data.uvs[i]);
        vertices.extend_from_slice(&tangents[i]);
    }
    vertices
}

fn vertex_layout() -> [wgpu::VertexAttribute; 4] {
    wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Float32x4]
}

/// 반사 프로브 굽기: 면 여섯의 프레임 값·그룹, 표본 1개 파이프라인, 칸마다 구운 열쇠.
struct Capture {
    buffers: Vec<wgpu::Buffer>,
    groups: Vec<wgpu::BindGroup>,
    pbr: wgpu::RenderPipeline,
    sky: wgpu::RenderPipeline,
    batches: Vec<Batch>,
    baked: [Option<u64>; crate::probe::PROBES],
    /// 이번 프레임에 굽는 칸
    slot: Option<usize>,
    /// 지금까지 구운 수
    bakes: u32,
}

impl Capture {
    fn new(device: &wgpu::Device, l: &Layouts) -> Self {
        Self {
            buffers: (0..CUBE_FACES)
                .map(|_| gpu::uniform_for::<FrameUniform>(device, "probe3d frame"))
                .collect(),
            groups: Vec::new(),
            pbr: pbr_pipeline(
                device,
                &[&l.frame, &l.object, &l.material],
                PbrKind::DoubleSided,
                1,
            ),
            sky: sky_pipeline(device, &l.frame, 1),
            batches: Vec::new(),
            baked: [None; crate::probe::PROBES],
            slot: None,
            bakes: 0,
        }
    }
}

/// 물결 좌표를 접는 주기 (m).
const WAVE_PERIOD_M: f64 = 4096.0;

/// 프로브 유니폼의 "켬" 표시 (그 위 소수 부분 = 확산 세기).
const PROBE_ON: f32 = 1.0;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PbrKind {
    Opaque,
    DoubleSided,
    Blend,
}

fn pbr_pipeline(
    device: &wgpu::Device,
    layouts: &[&wgpu::BindGroupLayout],
    kind: PbrKind,
    samples: u32,
) -> wgpu::RenderPipeline {
    let shader = gpu::shader(
        device,
        "pbr",
        &[
            shaders::FRAME3D,
            shaders::PBR_LIGHT,
            shaders::OBJECT3D,
            shaders::PBR,
        ],
    );
    let layout = gpu::pipeline_layout(device, "pbr", layouts);
    let attributes = vertex_layout();
    let blend = kind == PbrKind::Blend;
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("pbr"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(gpu::packed_vertices(
                &attributes,
                wgpu::VertexStepMode::Vertex,
            ))],
        },
        primitive: wgpu::PrimitiveState {
            cull_mode: (kind == PbrKind::Opaque).then_some(wgpu::Face::Back),
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(!blend),
            depth_compare: Some(wgpu::CompareFunction::Greater),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState {
            count: samples,
            ..Default::default()
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(gpu::color_target(
                HDR_FORMAT,
                blend.then_some(wgpu::BlendState::ALPHA_BLENDING),
            ))],
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn sky_pipeline(
    device: &wgpu::Device,
    frame: &wgpu::BindGroupLayout,
    samples: u32,
) -> wgpu::RenderPipeline {
    let shader = gpu::shader(device, "sky", &[shaders::FRAME3D, shaders::SKY]);
    let layout = gpu::pipeline_layout(device, "sky", &[frame]);
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("sky"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState {
            count: samples,
            ..Default::default()
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(gpu::color_target(HDR_FORMAT, None))],
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn line_resources(
    device: &wgpu::Device,
    camera_layout: &wgpu::BindGroupLayout,
) -> (
    wgpu::RenderPipeline,
    wgpu::Buffer,
    wgpu::BindGroup,
    wgpu::Buffer,
) {
    let camera = gpu::uniform_buffer(device, "debug3d camera", MAT4_BYTES);
    let group = gpu::bind_group(
        device,
        "debug3d camera",
        camera_layout,
        &[camera.as_entire_binding()],
    );
    let vertices = gpu::buffer(
        device,
        "debug3d lines",
        INITIAL_LINE_BYTES,
        wgpu::BufferUsages::VERTEX,
    );
    let pipeline = crate::renderer::line_pipeline(
        device,
        "debug3d",
        shaders::LINES3D,
        camera_layout,
        &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x4],
        wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        },
    );
    (pipeline, camera, group, vertices)
}

/// 깊이만 쓰는 파이프라인: 그림자 층(`prepass` 거짓) 또는 카메라 깊이 프리패스(reverse-Z).
fn depth_pipeline(
    device: &wgpu::Device,
    layouts: &[&wgpu::BindGroupLayout],
    prepass: bool,
) -> wgpu::RenderPipeline {
    let shader = gpu::shader(device, "shadow", &[shaders::OBJECT3D, shaders::SHADOW]);
    let layout = gpu::pipeline_layout(device, "shadow", layouts);
    let attributes = vertex_layout();
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("shadow"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: (VERTEX_FLOATS * 4) as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &attributes[..1],
            })],
        },
        // 그림자는 뒷면으로 그려 여드름(acne)을 줄인다.
        primitive: wgpu::PrimitiveState {
            cull_mode: Some(if prepass {
                wgpu::Face::Back
            } else {
                wgpu::Face::Front
            }),
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(if prepass {
                wgpu::CompareFunction::Greater
            } else {
                wgpu::CompareFunction::LessEqual
            }),
            stencil: wgpu::StencilState::default(),
            bias: if prepass {
                wgpu::DepthBiasState::default()
            } else {
                wgpu::DepthBiasState {
                    constant: 2,
                    slope_scale: 2.0,
                    clamp: 0.0,
                }
            },
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment: None,
        multiview_mask: None,
        cache: None,
    })
}

fn tonemap_pipeline(device: &wgpu::Device, layout: &wgpu::BindGroupLayout) -> wgpu::RenderPipeline {
    let shader = gpu::shader(
        device,
        "tonemap",
        &[shaders::FULLSCREEN_VS, shaders::TONEMAP],
    );
    let target = crate::renderer::alpha_target();
    gpu::fullscreen_pipeline(device, "tonemap", &[layout], &shader, "fs_main", target)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use glam::{Mat4, Vec3};

    use super::{SHADOW_LAYERS, evict_older_gltf, frame_uniform};
    use crate::extract::{Frame3d, Local3d, MeshKey};

    #[test]
    fn shadow_layers_go_to_sun_cascades_then_lights_until_full() {
        let local = |cone, shadows| Local3d {
            pos: Vec3::new(0.0, 3.0, 0.0),
            color: Vec3::ONE,
            range: 10.0,
            dir: Vec3::NEG_Y,
            cone,
            shadows,
        };
        let frame = Frame3d {
            active: true,
            view: Mat4::IDENTITY,
            fov: 1.0,
            near: 0.1,
            exposure: 1.0,
            suns: vec![(Vec3::Y, Vec3::ONE, true)],
            locals: vec![
                local(Some((0.2, 0.4)), true),
                local(None, true),
                local(None, true),
                local(Some((0.2, 0.4)), false),
            ],
            ..Frame3d::default()
        };
        let u = frame_uniform(&frame, 1.5);
        assert_eq!(u.params[3], 3.0, "해 캐스케이드 3");
        let layer = |i: usize| u.locals[i].extra[1];
        assert_eq!(
            (layer(0), layer(1)),
            (3.0, 4.0),
            "스폿 1층, 점광원은 다음 6층"
        );
        assert_eq!(
            layer(2),
            -1.0,
            "층이 모자라면 그림자 없음 (3 + 1 + 6 + 6 > {SHADOW_LAYERS})"
        );
        assert_eq!(layer(3), -1.0, "그림자를 끈 빛");
        assert_eq!(u.shadow_params[3], 10.0);
        assert!(
            u.locals[0].dir_cos[3] > 0.9 && u.locals[1].dir_cos[3] < -1.5,
            "스폿 cos·점광원 표시"
        );
    }

    #[test]
    fn reloaded_gltf_evicts_older_versions_of_the_same_model() {
        let mut meshes: HashMap<MeshKey, u8> = HashMap::new();
        for key in [
            MeshKey::Gltf(7, 1, 0, 0),
            MeshKey::Gltf(7, 1, 1, 0),
            MeshKey::Gltf(8, 1, 0, 0),
            MeshKey::Cube(1),
        ] {
            meshes.insert(key, 0);
        }
        let new = MeshKey::Gltf(7, 2, 0, 0);
        evict_older_gltf(&mut meshes, &new);
        meshes.insert(new, 0);
        let mut keys: Vec<String> = meshes.keys().map(|k| format!("{k:?}")).collect();
        keys.sort();
        assert_eq!(keys, ["Cube(1)", "Gltf(7, 2, 0, 0)", "Gltf(8, 1, 0, 0)"]);
        evict_older_gltf(&mut meshes, &MeshKey::Gltf(7, 2, 1, 0));
        assert_eq!(meshes.len(), 3);
    }
}
