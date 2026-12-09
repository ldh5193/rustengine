//! 3D Extract: 메시·빛·하늘·후처리·효과를 카메라 기준 f32 렌더 데이터로 옮긴다.

use std::collections::HashMap;
use std::sync::Arc;

use engine_asset::{AssetId, AssetRef, AssetServer, Assets, Image};
use engine_ecs::{Entity, World};
use engine_graphics::SkinnedMesh;
use engine_graphics::{
    AlphaMode3d, AmbientLight, Billboards3d, Camera3d, Color, DebugDraw, Decal3d, DirectionalLight,
    Fog3d, GeneratedMesh, GeneratedMeshes, GltfModel, GpuParticles3d, Lod3d, Material3d, Mesh3d,
    MeshData, MeshSource, PointLight, PostProcess3d, ReflectionProbe3d, Sky3d, SpotLight, Water3d,
};
use engine_transform::{DVec3, GlobalTransform, Vec3};
use glam::Mat4;

use crate::extract::ExtractedFrame;
use crate::three::ObjectUniform;

/// GPU 메시 캐시 열쇠.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum MeshKey {
    Cube(u32),
    Sphere(u32, u32),
    Plane(u32),
    /// (모델 에셋, 모델 버전, 메시, 프리미티브)
    Gltf(u64, u32, u32, u32),
    /// 카메라를 보는 사각형 (빌보드, 한 변 1)
    Quad,
    /// 코드로 만든 메시 (열쇠, 버전)
    Generated(u64, u32),
    /// 매 프레임 CPU로 휜 스킨 메시 (엔티티 번호)
    Skinned(u64),
}

impl MeshKey {
    fn of(
        source: &MeshSource,
        server: &mut AssetServer,
        models: &Assets<GltfModel>,
    ) -> Option<Self> {
        Some(match source {
            MeshSource::Cube { size } => Self::Cube(size.to_bits()),
            MeshSource::Sphere { radius, segments } => Self::Sphere(radius.to_bits(), *segments),
            MeshSource::Plane { size } => Self::Plane(size.to_bits()),
            MeshSource::Gltf {
                asset,
                mesh,
                primitive,
            } => {
                let id = server.resolve(asset)?;
                Self::Gltf(id.0, models.get(id)?.version, *mesh, *primitive)
            }
            MeshSource::Generated { key } => Self::Generated(*key, 0),
        })
    }

    pub(crate) fn primitive(&self) -> Option<MeshData> {
        Some(match self {
            Self::Cube(size) => MeshData::cube(f32::from_bits(*size)),
            Self::Sphere(radius, segments) => MeshData::sphere(f32::from_bits(*radius), *segments),
            Self::Plane(size) => MeshData::plane(f32::from_bits(*size)),
            Self::Quad => MeshData::quad(1.0),
            Self::Gltf(..) | Self::Skinned(_) | Self::Generated(..) => return None,
        })
    }
}

/// 3D 물체 하나 (카메라 기준 행렬).
#[derive(Debug, Clone)]
pub(crate) struct Object3d {
    pub mesh: MeshKey,
    pub uniform: ObjectUniform,
    /// 기본색·금속성 거칠기·노멀·차폐·발광 이미지 (0 = 없음)
    pub textures: [u64; 5],
    /// 반투명 (뒤에서 앞으로 섞어 그림)
    pub blend: bool,
    /// 양면
    pub double_sided: bool,
    /// 카메라까지 거리 (반투명 정렬)
    pub depth: f32,
    /// 경계 구 (카메라 기준 가운데, 반지름). 반지름 음수 = 컬링 안 함
    pub bounds: [f32; 4],
    /// 이번 프레임에 휜 정점 (`MeshKey::Skinned`일 때)
    pub skinned: Option<Arc<MeshData>>,
    /// 코드로 만든 메시 데이터 (`MeshKey::Generated`일 때, 처음 올릴 때만 씀)
    pub generated: Option<Arc<MeshData>>,
}

/// 점·스폿 빛 하나 (카메라 기준).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Local3d {
    pub pos: Vec3,
    /// 색 × 광도 (cd)
    pub color: Vec3,
    pub range: f32,
    /// 스폿이 비추는 방향
    pub dir: Vec3,
    /// 스폿 (안쪽, 바깥 반각 라디안). 점광원은 `None`
    pub cone: Option<(f32, f32)>,
    pub shadows: bool,
}

/// 하늘 (색은 밝기를 곱한 선형).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Sky3dData {
    pub top: Vec3,
    pub horizon: Vec3,
    pub bottom: Vec3,
    /// 이미지 번호 (0 = 그라데이션)
    pub image: u64,
    pub brightness: f32,
    /// 이미지 밉 수 (렌더러가 채움)
    pub mips: f32,
    pub lighting: f32,
}

/// 거리 안개.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Fog3dData {
    /// 색 × 밝기
    pub color: Vec3,
    pub density: f32,
    pub falloff: f32,
    pub start: f32,
    /// 카메라 월드 높이 (높이 안개)
    pub camera_y: f32,
}

impl std::fmt::Debug for ObjectUniform {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ObjectUniform").finish_non_exhaustive()
    }
}

/// 카메라의 안티에일리어싱·컬링 설정.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct CameraOptions {
    /// FXAA
    pub antialias: bool,
    /// MSAA 표본 수 (1 또는 4)
    pub msaa: u32,
    /// TAA
    pub taa: bool,
    /// 가림 컬링
    pub occlusion: bool,
}

/// 3D 프레임 데이터 (카메라 기준 상대 좌표, f32).
#[derive(Debug, Default)]
pub(crate) struct Frame3d {
    /// 3D 카메라가 있다
    pub active: bool,
    /// 카메라 회전의 역 (카메라가 원점)
    pub view: Mat4,
    pub fov: f32,
    pub near: f32,
    pub exposure: f32,
    /// 카메라의 안티에일리어싱·컬링 설정
    pub options: CameraOptions,
    /// 카메라 월드 위치
    pub eye: DVec3,
    pub objects: Vec<Object3d>,
    /// (빛이 오는 쪽, 색 × lux, 그림자)
    pub suns: Vec<(Vec3, Vec3, bool)>,
    /// 점·스폿 빛
    pub locals: Vec<Local3d>,
    pub ambient: Vec3,
    pub sky: Option<Sky3dData>,
    pub fog: Option<Fog3dData>,
    /// 메시별 로컬 경계 구 (프레임을 넘어 유지)
    pub bounds: HashMap<MeshKey, [f32; 4]>,
    /// LOD로 바꾼 물체 수, 거리로 뺀 물체 수
    pub lod: (u32, u32),
    /// 섞은 후처리 (볼륨이 없으면 기본값)
    pub post: PostProcess3d,
    /// 자동 노출 이번 프레임 섞기 비율 (1 - e^(-dt × 빠르기))
    pub adapt: f32,
    /// 3D 디버그 선 (카메라 기준 시작, 끝, 색)
    pub lines: Vec<(Vec3, Vec3, [f32; 4])>,
    /// 데칼 (그리는 순서대로)
    pub decals: Vec<Decal3dData>,
    /// 반사 프로브 (카메라에 가까운 순, 4개까지)
    pub probes: Vec<Probe3dData>,
    /// GPU 파티클 이미터
    pub gpu_emitters: Vec<GpuEmitterData>,
    /// 이번 프레임 시간 (초)
    pub dt: f32,
    /// 지난 시간 (초, 물결)
    pub time: f32,
    /// 물 표면
    pub waters: Vec<Water3dData>,
    /// 체적 안개 (꺼져 있으면 `None`)
    pub volumetric: Option<Volumetric3dData>,
}

/// 물 하나: 단위 사각형(XZ ±0.5) → 카메라 기준 월드 행렬, 색, (물결 세기, 파장, 빠르기, 물가 깊이).
#[derive(Debug, Clone)]
pub(crate) struct Water3dData {
    pub model: Mat4,
    pub color: [f32; 4],
    pub waves: [f32; 4],
}

/// 체적 안개 설정.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Volumetric3dData {
    pub strength: f32,
    pub range: f32,
    pub anisotropy: f32,
}

/// GPU 파티클 이미터 하나 (엔티티 열쇠, 월드 위치, 뿜는 축 등).
#[derive(Debug, Clone)]
pub(crate) struct GpuEmitterData {
    pub key: u64,
    pub world: DVec3,
    pub axis: Vec3,
    pub spread_cos: f32,
    pub gravity: Vec3,
    pub drag: f32,
    pub lifetime: [f32; 2],
    pub speed: [f32; 2],
    pub size: [f32; 2],
    pub brightness: f32,
    pub radius: f32,
    pub start_color: [f32; 4],
    pub end_color: [f32; 4],
    pub rate: f32,
    pub capacity: u32,
    pub seed: u32,
    pub playing: bool,
}

/// 반사 프로브 하나 (카메라 기준 위치, 상자 반 크기, 밝기, 다시 구울지 가리는 열쇠).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Probe3dData {
    pub position: Vec3,
    pub extent: Vec3,
    pub intensity: f32,
    /// 확산 간접광 세기 (0..1)
    pub diffuse: f32,
    pub key: u64,
}

/// 데칼 하나: 단위 상자(±0.5) → 카메라 기준 월드 행렬, 색, 이미지 번호, (거칠기, 발광).
#[derive(Debug, Clone)]
pub(crate) struct Decal3dData {
    pub model: Mat4,
    pub color: [f32; 4],
    pub image: u64,
    pub params: [f32; 2],
}

fn image_id(
    server: &mut AssetServer,
    images: &mut Assets<Image>,
    reference: Option<&AssetRef>,
) -> u64 {
    let Some(reference) = reference else {
        return 0;
    };
    let Some(id) = server.resolve(reference) else {
        return 0;
    };
    server.request(id, images);
    if images.get(id).is_some() { id.0 } else { 0 }
}

fn relative3(position: DVec3, camera: DVec3) -> Vec3 {
    (position - camera).as_vec3()
}

/// 스킨 메시면 뼈의 지금 자세로 정점을 휜다 (메시 엔티티 공간).
fn skin(
    world: &World,
    entity: Entity,
    key: &MeshKey,
    global: &GlobalTransform,
    models: &Assets<GltfModel>,
) -> Option<Arc<MeshData>> {
    let skin = world.get::<SkinnedMesh>(entity)?;
    let MeshKey::Gltf(asset, _, mesh, primitive) = *key else {
        return None;
    };
    let data = &models
        .get(AssetId(asset))?
        .meshes
        .get(mesh as usize)?
        .get(primitive as usize)?
        .0;
    if data.joints.is_empty() {
        return None;
    }
    let to_mesh =
        Mat4::from_scale_rotation_translation(global.scale, global.rotation, Vec3::ZERO).inverse();
    let matrices: Vec<Mat4> = skin
        .joints
        .iter()
        .zip(skin.inverse_bind.iter())
        .map(|(joint, bind)| {
            let g = world
                .get::<GlobalTransform>(*joint)
                .copied()
                .unwrap_or(*global);
            let joint = Mat4::from_scale_rotation_translation(
                g.scale,
                g.rotation,
                relative3(g.translation, global.translation),
            );
            to_mesh * joint * Mat4::from_cols_array_2d(bind)
        })
        .collect();
    Some(Arc::new(data.skinned(&matrices)))
}

pub(crate) fn extract_3d(world: &mut World) {
    let Some(mut frame) = world.remove_resource::<ExtractedFrame>() else {
        return;
    };
    let server = world.remove_resource::<AssetServer>();
    let images = world.remove_resource::<Assets<Image>>();
    let models = world
        .remove_resource::<Assets<GltfModel>>()
        .unwrap_or_default();
    if let (Some(mut server), Some(mut images)) = (server, images) {
        fill_3d(world, &mut frame.three, &mut server, &mut images, &models);
        world.insert_resource(server);
        world.insert_resource(images);
    } else {
        frame.three.active = false;
    }
    world.insert_resource(models);
    world.insert_resource(frame);
}

/// `Lod3d`가 있으면 카메라 거리로 고른 메시 (거리로 빼면 `None`). `lod` = (바꾼 수, 뺀 수).
fn lod_source(
    world: &World,
    entity: Entity,
    source: MeshSource,
    global: &GlobalTransform,
    origin: DVec3,
    lod: &mut (u32, u32),
) -> Option<MeshSource> {
    let Some(levels) = world.get::<Lod3d>(entity) else {
        return Some(source);
    };
    #[expect(
        clippy::cast_possible_truncation,
        reason = "LOD를 고르는 거리는 f32 정밀도면 충분하다"
    )]
    let distance = (global.translation - origin).length() as f32;
    let Some(picked) = levels.pick(&source, distance) else {
        lod.1 += 1;
        return None;
    };
    if *picked != source {
        lod.0 += 1;
    }
    Some(picked.clone())
}

/// 빛·빌보드·메시 입자·데칼.
fn fill_effects(
    world: &mut World,
    three: &mut Frame3d,
    (server, images, models): (&mut AssetServer, &mut Assets<Image>, &Assets<GltfModel>),
    (origin, facing): (DVec3, glam::Quat),
) {
    fill_lights(world, three, (server, images), origin);
    fill_billboards(world, three, (server, images), (origin, facing));
    fill_mesh_particles(world, three, (server, images, models), origin);
    fill_decals(world, three, (server, images), origin);
    fill_probes(world, three, origin);
    three.gpu_emitters = world
        .query::<(Entity, &GpuParticles3d, &GlobalTransform)>()
        .map(|(e, p, g)| GpuEmitterData {
            key: e.to_bits(),
            world: g.translation,
            axis: (g.rotation * Vec3::Y).normalize_or(Vec3::Y),
            spread_cos: (p.spread.clamp(0.0, 360.0) * 0.5).to_radians().cos(),
            gravity: p.gravity,
            drag: p.drag,
            lifetime: [p.lifetime.x, p.lifetime.y.max(p.lifetime.x)],
            speed: [p.speed.x, p.speed.y.max(p.speed.x)],
            size: [p.size.x, p.size.y],
            brightness: p.brightness,
            radius: p.radius,
            start_color: p.start_color.to_array(),
            end_color: p.end_color.to_array(),
            rate: p.rate.max(0.0),
            capacity: p.capacity,
            seed: p.seed,
            playing: p.playing,
        })
        .collect();
}

fn fill_probes(world: &mut World, three: &mut Frame3d, origin: DVec3) {
    three.probes.clear();
    let mut found: Vec<(Entity, ReflectionProbe3d, GlobalTransform)> = world
        .query::<(Entity, &ReflectionProbe3d, &GlobalTransform)>()
        .map(|(e, p, g)| (e, p.clone(), *g))
        .collect();
    found.sort_by(|a, b| {
        (a.2.translation - origin)
            .length_squared()
            .total_cmp(&(b.2.translation - origin).length_squared())
    });
    for (entity, probe, global) in found.into_iter().take(crate::three::probe::PROBES) {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        std::hash::Hash::hash(
            &(
                entity.to_bits(),
                probe.revision,
                global.translation.to_array().map(f64::to_bits),
            ),
            &mut h,
        );
        three.probes.push(Probe3dData {
            position: relative3(global.translation, origin),
            extent: probe.extent,
            intensity: probe.intensity,
            diffuse: probe.diffuse.clamp(0.0, 1.0),
            key: std::hash::Hasher::finish(&h),
        });
    }
}

fn fill_decals(
    world: &mut World,
    three: &mut Frame3d,
    (server, images): (&mut AssetServer, &mut Assets<Image>),
    origin: DVec3,
) {
    three.decals.clear();
    let mut found: Vec<(Decal3d, GlobalTransform)> = world
        .query::<(&Decal3d, &GlobalTransform)>()
        .map(|(d, g)| (d.clone(), *g))
        .collect();
    found.sort_by_key(|(d, _)| d.order);
    for (d, g) in found {
        let model = Mat4::from_scale_rotation_translation(
            g.scale * d.size,
            g.rotation,
            relative3(g.translation, origin),
        );
        three.decals.push(Decal3dData {
            model,
            color: d.color.to_array(),
            image: image_id(server, images, d.image.as_ref()),
            params: [d.roughness, d.brightness],
        });
    }
}

/// 메시 입자를 조명 받는 물체로 (같은 메시·텍스처끼리 인스턴싱).
fn fill_mesh_particles(
    world: &World,
    three: &mut Frame3d,
    (server, images, models): (&mut AssetServer, &mut Assets<Image>, &Assets<GltfModel>),
    origin: DVec3,
) {
    let Some(boards) = world.resource::<Billboards3d>() else {
        return;
    };
    for p in &boards.meshes {
        let Some(mut key) = MeshKey::of(&p.source, server, models) else {
            continue;
        };
        let generated = generated_mesh(world, &mut key);
        let m = &p.material;
        let model = Mat4::from_scale_rotation_translation(
            Vec3::splat(p.size),
            p.rotation,
            relative3(p.position, origin),
        );
        let local = match &generated {
            Some(g) => mesh_bounds(&g.data),
            None => local_bounds(&mut three.bounds, &key, models),
        };
        let mut object = object_3d(
            (key, None),
            m,
            model,
            [
                image_id(server, images, m.base_color_texture.as_ref()),
                image_id(server, images, m.metallic_roughness_texture.as_ref()),
                image_id(server, images, m.normal_texture.as_ref()),
                image_id(server, images, m.occlusion_texture.as_ref()),
                image_id(server, images, m.emissive_texture.as_ref()),
            ],
        );
        object.generated = generated.map(|g| g.data);
        let center = model.transform_point3(Vec3::new(local[0], local[1], local[2]));
        object.bounds = [center.x, center.y, center.z, local[3] * p.size];
        three.objects.push(object);
    }
}

/// 빌보드(3D 파티클)를 조명 없는 반투명 사각형 물체로.
fn fill_billboards(
    world: &World,
    three: &mut Frame3d,
    (server, images): (&mut AssetServer, &mut Assets<Image>),
    (origin, facing): (DVec3, glam::Quat),
) {
    let Some(boards) = world.resource::<Billboards3d>() else {
        return;
    };
    let material = Material3d {
        unlit: true,
        alpha_mode: AlphaMode3d::Blend,
        ..Material3d::default()
    };
    for b in &boards.items {
        let image = if b.image.path.is_empty() {
            0
        } else {
            image_id(server, images, Some(&b.image))
        };
        let model = Mat4::from_scale_rotation_translation(
            Vec3::splat(b.size),
            facing,
            relative3(b.position, origin),
        );
        let m = Material3d {
            base_color: Color::rgba(0.0, 0.0, 0.0, b.color.a),
            emissive: Color::rgba(b.color.r, b.color.g, b.color.b, 1.0),
            emissive_strength: b.brightness,
            emissive_texture: (image != 0).then(|| b.image.clone()),
            ..material.clone()
        };
        let mut object = object_3d((MeshKey::Quad, None), &m, model, [image, 0, 0, 0, image]);
        let c = model.w_axis.truncate();
        object.bounds = [c.x, c.y, c.z, b.size * 0.75];
        three.objects.push(object);
    }
}

/// 카메라 위치에서 후처리 볼륨을 우선순위대로 섞는다.
fn blend_post(world: &mut World, camera: DVec3) -> PostProcess3d {
    let found: Vec<(Entity, PostProcess3d)> = world
        .query::<(Entity, &PostProcess3d)>()
        .map(|(e, v)| (e, v.clone()))
        .collect();
    let mut volumes: Vec<(PostProcess3d, f32)> = found
        .into_iter()
        .map(|(e, v)| {
            let g = world.get::<GlobalTransform>(e).copied().unwrap_or_default();
            let weight = if v.extent == Vec3::ZERO {
                1.0
            } else {
                let local = g.rotation.inverse() * relative3(camera, g.translation);
                let outside = (local.abs() - v.extent).max(Vec3::ZERO).length();
                if v.blend_distance > 0.0 {
                    (1.0 - outside / v.blend_distance).clamp(0.0, 1.0)
                } else if outside > 0.0 {
                    0.0
                } else {
                    1.0
                }
            };
            (v, weight)
        })
        .filter(|(_, w)| *w > 0.0)
        .collect();
    volumes.sort_by_key(|(v, _)| v.priority);
    let mut out = PostProcess3d::default();
    for (v, w) in volumes {
        let mix = |a: f32, b: f32| a + (b - a) * w;
        out.bloom_intensity = mix(out.bloom_intensity, v.bloom_intensity);
        out.bloom_threshold = mix(out.bloom_threshold, v.bloom_threshold);
        out.exposure_compensation = mix(out.exposure_compensation, v.exposure_compensation);
        out.adapt_speed = mix(out.adapt_speed, v.adapt_speed);
        out.auto_range = [
            mix(out.auto_range[0], v.auto_range[0]),
            mix(out.auto_range[1], v.auto_range[1]),
        ];
        out.contrast = mix(out.contrast, v.contrast);
        out.saturation = mix(out.saturation, v.saturation);
        out.temperature = mix(out.temperature, v.temperature);
        out.vignette = mix(out.vignette, v.vignette);
        out.ambient_occlusion = mix(out.ambient_occlusion, v.ambient_occlusion);
        out.ao_radius = mix(out.ao_radius, v.ao_radius);
        out.ao_direct = mix(out.ao_direct, v.ao_direct);
        if w >= 0.5 {
            out.auto_exposure = v.auto_exposure;
        }
    }
    out
}

/// 생성 메시면 버전을 열쇠에 넣고 메시를 돌려준다 (아니거나 아직 없으면 `None`).
fn generated_mesh(world: &World, key: &mut MeshKey) -> Option<GeneratedMesh> {
    let MeshKey::Generated(k, _) = *key else {
        return None;
    };
    let mesh = world
        .resource::<GeneratedMeshes>()
        .and_then(|g| g.meshes.get(&k))
        .cloned()?;
    *key = MeshKey::Generated(k, mesh.version);
    Some(mesh)
}

/// 메시 정점의 경계 구 (축 상자 가운데, 가장 먼 정점까지).
fn mesh_bounds(data: &MeshData) -> [f32; 4] {
    let (lo, hi) = data.positions.iter().fold(
        (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)),
        |(lo, hi), p| (lo.min(Vec3::from(*p)), hi.max(Vec3::from(*p))),
    );
    if lo.x > hi.x {
        return [0.0, 0.0, 0.0, -1.0];
    }
    let center = (lo + hi) * 0.5;
    let radius = data
        .positions
        .iter()
        .map(|p| Vec3::from(*p).distance(center))
        .fold(0.0, f32::max);
    [center.x, center.y, center.z, radius]
}

/// 메시 열쇠의 로컬 경계 구 (캐시, 모르면 컬링 안 함).
fn local_bounds(
    cache: &mut HashMap<MeshKey, [f32; 4]>,
    key: &MeshKey,
    models: &Assets<GltfModel>,
) -> [f32; 4] {
    if let Some(b) = cache.get(key) {
        return *b;
    }
    let bounds = match key {
        MeshKey::Gltf(asset, _, mesh, primitive) => models
            .get(AssetId(*asset))
            .and_then(|m| m.meshes.get(*mesh as usize))
            .and_then(|p| p.get(*primitive as usize))
            .map_or([0.0, 0.0, 0.0, -1.0], |(d, _)| mesh_bounds(d)),
        other => other
            .primitive()
            .map_or([0.0, 0.0, 0.0, -1.0], |d| mesh_bounds(&d)),
    };
    if let MeshKey::Gltf(asset, version, ..) = *key {
        cache.retain(|k, _| !matches!(*k, MeshKey::Gltf(a, v, ..) if a == asset && v != version));
    }
    cache.insert(key.clone(), bounds);
    bounds
}

/// 그릴 물체 하나: 유니폼(행렬·색·알파·노멀 세기·차폐)과 텍스처·정렬 정보.
fn object_3d(
    (mesh, skinned): (MeshKey, Option<Arc<MeshData>>),
    m: &Material3d,
    model: Mat4,
    textures: [u64; 5],
) -> Object3d {
    let emissive = Vec3::new(m.emissive.r, m.emissive.g, m.emissive.b) * m.emissive_strength;
    let cutoff = if m.alpha_mode == AlphaMode3d::Mask {
        m.alpha_cutoff.max(1e-4)
    } else {
        0.0
    };
    let flag = |b: bool| if b { 1.0 } else { 0.0 };
    Object3d {
        mesh,
        uniform: ObjectUniform {
            model: model.to_cols_array_2d(),
            normal: model.inverse().transpose().to_cols_array_2d(),
            base_color: m.base_color.to_array(),
            emissive: emissive.extend(0.0).to_array(),
            params: [m.metallic, m.roughness, flag(m.unlit), cutoff],
            extra: [
                m.normal_scale,
                if m.occlusion_texture.is_some() {
                    m.occlusion_strength
                } else {
                    0.0
                },
                flag(textures[2] != 0),
                flag(m.double_sided),
            ],
            _pad: [[0.0; 4]; 4],
        },
        textures,
        blend: m.alpha_mode == AlphaMode3d::Blend,
        double_sided: m.double_sided,
        depth: model.w_axis.truncate().length(),
        bounds: [0.0, 0.0, 0.0, -1.0],
        skinned,
        generated: None,
    }
}

/// 해·점·스폿 빛, 환경광, 하늘, 안개 (카메라 기준).
fn fill_lights(
    world: &mut World,
    three: &mut Frame3d,
    (server, images): (&mut AssetServer, &mut Assets<Image>),
    origin: DVec3,
) {
    let color = |c: Color| Vec3::new(c.r, c.g, c.b);
    for (light, global) in world.query::<(&DirectionalLight, &GlobalTransform)>() {
        let toward = (global.rotation * Vec3::Z).normalize_or(Vec3::Y);
        three.suns.push((
            toward,
            color(light.color) * light.illuminance,
            light.shadows,
        ));
    }
    for (light, global) in world.query::<(&PointLight, &GlobalTransform)>() {
        let candela = light.intensity / (4.0 * std::f32::consts::PI);
        three.locals.push(Local3d {
            pos: relative3(global.translation, origin),
            color: color(light.color) * candela,
            range: light.range.max(0.01),
            dir: Vec3::NEG_Z,
            cone: None,
            shadows: light.shadows,
        });
    }
    for (light, global) in world.query::<(&SpotLight, &GlobalTransform)>() {
        let candela = light.intensity / (4.0 * std::f32::consts::PI);
        let outer = light.outer_angle.clamp(1.0, 89.0).to_radians();
        let inner = light.inner_angle.to_radians().clamp(0.0, outer * 0.999);
        three.locals.push(Local3d {
            pos: relative3(global.translation, origin),
            color: color(light.color) * candela,
            range: light.range.max(0.01),
            dir: (global.rotation * Vec3::NEG_Z).normalize_or(Vec3::NEG_Z),
            cone: Some((inner, outer)),
            shadows: light.shadows,
        });
    }
    // 그림자 켠 빛을 앞으로 (층이 모자라면 뒤의 빛부터 그림자 없음)
    three.locals.sort_by_key(|l| !l.shadows);
    three.ambient = world
        .query::<&AmbientLight>()
        .next()
        .map_or(Vec3::ZERO, |a| color(a.color) * a.brightness);
    three.sky = world.query::<&Sky3d>().next().cloned().map(|s| Sky3dData {
        top: color(s.top) * s.brightness,
        horizon: color(s.horizon) * s.brightness,
        bottom: color(s.bottom) * s.brightness,
        image: image_id(server, images, s.image.as_ref()),
        brightness: s.brightness,
        mips: 1.0,
        lighting: s.lighting,
    });
    #[expect(
        clippy::cast_possible_truncation,
        reason = "안개 밀도에 쓰는 카메라 높이는 f32 정밀도면 충분하다"
    )]
    let camera_y = origin.y as f32;
    three.volumetric = world
        .query::<&Fog3d>()
        .next()
        .filter(|f| f.volumetric > 0.0 && f.density > 0.0)
        .map(|f| Volumetric3dData {
            strength: f.volumetric,
            range: f.volumetric_range.max(1.0),
            anisotropy: f.volumetric_anisotropy,
        });
    three.waters = world
        .query::<(&Water3d, &GlobalTransform)>()
        .map(|(w, g)| Water3dData {
            model: Mat4::from_scale_rotation_translation(
                g.scale * Vec3::new(w.size.x, 1.0, w.size.y),
                g.rotation,
                relative3(g.translation, origin),
            ),
            color: w.color.to_array(),
            waves: [w.wave_strength, w.wave_length, w.wave_speed, w.shore_fade],
        })
        .collect();
    three.fog = world.query::<&Fog3d>().next().map(|f| Fog3dData {
        color: color(f.color) * f.brightness,
        density: f.density.max(0.0),
        falloff: f.height_falloff.max(0.0),
        start: f.start.max(0.0),
        camera_y,
    });
}

/// 순서가 가장 높은 3D 카메라 값을 넣고 그 위치·방향을 돌려준다 (카메라가 없으면 3D를 끈다).
fn fill_camera(world: &mut World, three: &mut Frame3d) -> Option<GlobalTransform> {
    let found = world
        .query::<(&Camera3d, &GlobalTransform)>()
        .max_by_key(|(c, _)| c.order)
        .map(|(c, t)| (*c, *t));
    three.active = found.is_some();
    let (camera, eye) = found?;
    three.view = Mat4::from_quat(eye.rotation.inverse());
    three.fov = camera.fov_degrees.to_radians();
    three.near = camera.near.max(1e-4);
    three.exposure = camera.exposure();
    three.options = CameraOptions {
        antialias: camera.antialias,
        msaa: if camera.msaa > 1 { 4 } else { 1 },
        taa: camera.taa,
        occlusion: camera.occlusion_culling,
    };
    three.eye = eye.translation;
    Some(eye)
}

fn fill_3d(
    world: &mut World,
    three: &mut Frame3d,
    server: &mut AssetServer,
    images: &mut Assets<Image>,
    models: &Assets<GltfModel>,
) {
    three.objects.clear();
    three.suns.clear();
    three.locals.clear();
    three.lines.clear();
    let Some(eye) = fill_camera(world, three) else {
        return;
    };
    let origin = eye.translation;
    let found: Vec<(Entity, MeshSource, GlobalTransform)> = world
        .query::<(Entity, &Mesh3d, &GlobalTransform)>()
        .map(|(e, m, t)| (e, m.source.clone(), *t))
        .collect();
    three.lod = (0, 0);
    let defaults = Material3d::default();
    for (entity, source, global) in found {
        let Some(source) = lod_source(world, entity, source, &global, origin, &mut three.lod)
        else {
            continue;
        };
        let Some(mut key) = MeshKey::of(&source, server, models) else {
            continue;
        };
        let generated = generated_mesh(world, &mut key);
        if matches!(key, MeshKey::Generated(..)) && generated.is_none() {
            continue;
        }
        let skinned = skin(world, entity, &key, &global, models);
        if skinned.is_some() {
            key = MeshKey::Skinned(entity.to_bits());
        }
        let m = world.get::<Material3d>(entity).unwrap_or(&defaults).clone();
        let model = Mat4::from_scale_rotation_translation(
            global.scale,
            global.rotation,
            relative3(global.translation, origin),
        );
        let local = match (&skinned, &generated) {
            (Some(data), _) => mesh_bounds(data),
            (None, Some(g)) => mesh_bounds(&g.data),
            _ => local_bounds(&mut three.bounds, &key, models),
        };
        let mut object = object_3d(
            (key, skinned),
            &m,
            model,
            [
                image_id(server, images, m.base_color_texture.as_ref()),
                image_id(server, images, m.metallic_roughness_texture.as_ref()),
                image_id(server, images, m.normal_texture.as_ref()),
                image_id(server, images, m.occlusion_texture.as_ref()),
                image_id(server, images, m.emissive_texture.as_ref()),
            ],
        );
        if let Some(g) = generated {
            if object.textures[0] == 0 {
                object.textures[0] = g.albedo.unwrap_or(0);
            }
            object.generated = Some(g.data);
        }
        let center = model.transform_point3(Vec3::new(local[0], local[1], local[2]));
        let scale = global.scale.abs().max_element();
        object.bounds = [center.x, center.y, center.z, local[3] * scale];
        three.objects.push(object);
    }
    fill_effects(
        world,
        three,
        (server, images, models),
        (origin, eye.rotation),
    );
    three.post = blend_post(world, origin);
    let dt = world
        .resource::<engine_time::Time>()
        .map_or(0.0, engine_time::Time::delta_secs);
    three.adapt = 1.0 - (-dt * three.post.adapt_speed.max(0.0)).exp();
    three.dt = dt;
    #[expect(
        clippy::cast_possible_truncation,
        reason = "물결 위상용: 한 시간 주기로 접어 f32 정밀도를 지킨다"
    )]
    {
        three.time = world
            .resource::<engine_time::Time>()
            .map_or(0.0, |t| t.elapsed_secs().rem_euclid(3600.0)) as f32;
    }
    if let Some(debug) = world.resource::<DebugDraw>() {
        debug.for_each_segment_3d(|from, to, c| {
            three
                .lines
                .push((relative3(from, origin), relative3(to, origin), c.to_array()));
        });
    }
}

#[cfg(test)]
mod tests {
    use engine_asset::{AssetServer, Assets, Image, LoadMode};
    use engine_ecs::World;
    use engine_graphics::{Camera3d, Mesh3d};
    use engine_transform::{GlobalTransform, Transform};

    use super::extract_3d;
    use crate::extract::ExtractedFrame;

    #[test]
    fn far_from_origin_is_as_precise_as_near() {
        let relative_at = |base: f64| {
            let mut world = World::new();
            world.insert_resource(AssetServer::new(
                std::env::temp_dir(),
                LoadMode::Sync,
                false,
            ));
            world.insert_resource(Assets::<Image>::default());
            world.insert_resource(ExtractedFrame::default());
            let eye = Transform::from_xyz(base + 0.123_456, 1.5, 4.25);
            let cube = Transform::from_xyz(base + 0.623_456, 0.75, 1.0);
            world.spawn((Camera3d::default(), GlobalTransform::from(eye)));
            world.spawn((Mesh3d::cube(1.0), GlobalTransform::from(cube)));
            extract_3d(&mut world);
            let frame = world.resource::<ExtractedFrame>().unwrap();
            frame.three.objects[0].uniform.model[3]
        };
        let near = relative_at(0.0);
        let far = relative_at(1.0e7);
        assert_eq!(near, [0.5, -0.75, -3.25, 1.0]);
        assert_eq!(far, near, "1e7 m 밖에서도 같은 상대 위치");
    }
}
