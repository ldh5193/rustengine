//! Extract: 게임 월드 → 렌더 데이터. 위치는 f64로 카메라를 뺀 뒤 f32로 줄인다.

use std::collections::HashMap;
use std::sync::Arc;

use engine_asset::{AssetId, AssetRef, AssetServer, Assets, Image, LoadState};
use engine_ecs::{Entity, Query, Res, ResMut, World};
use engine_graphics::{
    AlphaMode3d, AmbientLight, BatchSprite, Billboards3d, Camera3d, CameraView2d, ClearColor,
    Color, DebugDraw, Decal3d, DirectionalLight, Fog3d, GeneratedMesh, GeneratedMeshes, GltfModel,
    GpuParticles3d, Light2d, Lighting2d, Lod3d, Material3d, Mesh3d, MeshData, MeshSource,
    PointLight, PostProcess3d, ReflectionProbe3d, Sky3d, SortKey, SortingLayers, SpotLight, Sprite,
    SpriteBatches, Water3d,
};
use engine_graphics::{
    Bloom2d, LightOccluder2d, MaskInteraction, SkinnedMesh, SpriteEffects, SpriteMask,
    SpriteMaterial, SpriteNormalMap,
};
use engine_transform::{DVec3, GlobalTransform, Vec3};
use glam::Mat4;

use crate::render3d::ObjectUniform;

/// 렌더 스레드로 넘길 스프라이트 하나 (모두 f32, 카메라 기준).
#[derive(Debug, Clone, Copy)]
pub(crate) struct SpriteData {
    pub center: [f32; 2],
    /// 0이면 이미지 크기를 쓴다 (렌더러가 채움).
    pub size: [f32; 2],
    pub scale: [f32; 2],
    pub axis: [f32; 2],
    pub anchor: [f32; 2],
    pub color: [f32; 4],
    pub flip_x: bool,
    pub sort: SortKey,
    /// 이미지 영역 (x, y, w, h 픽셀). w·h가 0이면 전체.
    pub rect: [f32; 4],
    /// 이미지 번호 (`AssetId`). 0 = 단색.
    pub image: u64,
    /// 이미지를 찾거나 읽지 못함 (자홍색으로 그린다).
    pub missing: bool,
    /// 9-슬라이스 테두리 (왼쪽, 오른쪽, 위, 아래 픽셀). 모두 0이면 끔.
    pub slice: [f32; 4],
    pub entity: Entity,
    /// 효과 번호 (`ExtractedFrame::fx`, 없으면 [`NO_FX`]).
    pub fx: u32,
}

/// 효과가 없는 스프라이트.
pub(crate) const NO_FX: u32 = u32::MAX;

/// 스프라이트 효과·머티리얼·마스크 (렌더러로 넘길 값).
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct FxData {
    /// (색, 세기)
    pub flash: [f32; 4],
    /// (색, 두께 픽셀)
    pub outline: [f32; 4],
    /// (경계 색, 양)
    pub dissolve: [f32; 4],
    pub params: [f32; 8],
    /// (시간, 외곽선 알파, 0, 0)
    pub extra: [f32; 4],
    /// 사용자 셰이더 에셋 번호 (0 = 내장)
    pub shader: u64,
    pub emissive: bool,
    /// 0 무시, 1 안, 2 밖
    pub mask: u8,
    /// 마스크 모양으로만 쓴다 (그리지 않음)
    pub is_mask: bool,
}

/// 사용자 셰이더 (바뀔 때마다 `revision`이 오른다).
#[derive(Debug, Clone)]
pub(crate) struct ShaderData {
    pub id: u64,
    pub revision: u64,
    pub path: String,
    pub source: Result<Arc<str>, String>,
}

/// 읽은 셰이더 글자 캐시 (파일이 바뀌면 다시 읽는다).
#[derive(Debug, Default)]
pub(crate) struct ShaderCache {
    entries: std::collections::HashMap<u64, ShaderData>,
    next: u64,
}

/// 2D 점광원 (카메라 기준).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Light2dData {
    pub center: [f32; 2],
    pub radius: f32,
    /// 선형 색 × 세기
    pub color: [f32; 4],
    pub height: f32,
    pub shadows: bool,
}

/// 렌더 스레드로 넘길 스프라이트 묶음 하나 (원점은 카메라 기준).
#[derive(Debug, Clone)]
pub(crate) struct BatchData {
    pub key: u64,
    pub revision: u64,
    pub origin: [f32; 2],
    pub sort: SortKey,
    /// 이미지 번호 (`AssetId`). 0 = 단색.
    pub image: u64,
    pub sprites: Arc<[BatchSprite]>,
    pub bounds: [f32; 4],
}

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

/// 한 프레임의 렌더 데이터. 프레임마다 내용만 바꾸고 할당은 재사용한다.
#[derive(Debug, Default)]
pub(crate) struct ExtractedFrame {
    pub three: Frame3d,
    pub zoom: f32,
    pub clear: Color,
    pub sprites: Vec<SpriteData>,
    /// z 순서로 정렬된 스프라이트 묶음.
    pub batches: Vec<BatchData>,
    /// (시작, 끝, 색) — 카메라 기준.
    pub lines: Vec<([f32; 2], [f32; 2], [f32; 4])>,
    /// 2D 조명 환경광 (`Lighting2d`가 없으면 `None` = 조명 끔).
    pub ambient2d: Option<[f32; 4]>,
    pub lights2d: Vec<Light2dData>,
    pub fx: Vec<FxData>,
    /// 이번 프레임에 쓰는 사용자 셰이더.
    pub shaders: Vec<ShaderData>,
    /// 화면 페이드 (색, 알파). 알파 0이면 `None`.
    pub fade: Option<[f32; 4]>,
    /// 빛 가림막 네 모서리 (카메라 기준, 둘레 순서).
    /// 가림막 꼭짓점 (카메라 기준), 가림막마다 `occluders`의 (시작, 수)
    pub occluder_points: Vec<[f32; 2]>,
    pub occluders: Vec<(u32, u32)>,
    /// 노멀맵 스프라이트: (스프라이트 번호, 노멀맵 이미지 번호).
    pub normal_sprites: Vec<(usize, u64)>,
    /// 블룸 (세기, 문턱).
    pub bloom: Option<(f32, f32)>,
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "카메라 기준 상대 좌표라 f32로 줄여도 화면 근처는 정밀하다"
)]
fn relative(position: DVec3, camera: DVec3) -> [f32; 2] {
    let d = position - camera;
    [d.x as f32, d.y as f32]
}

#[expect(
    clippy::too_many_arguments,
    reason = "시스템 매개변수 (리소스마다 하나)"
)]
pub(crate) fn extract(
    sprites: Query<(Entity, &Sprite, &GlobalTransform)>,
    view: Res<CameraView2d>,
    layers: Res<SortingLayers>,
    debug: Res<DebugDraw>,
    clear: Res<ClearColor>,
    mut server: ResMut<AssetServer>,
    mut images: ResMut<Assets<Image>>,
    mut frame: ResMut<ExtractedFrame>,
) {
    let (zoom, camera) = (view.zoom, view.position);
    let frame = &mut *frame;
    frame.zoom = zoom;
    frame.clear = clear.0;
    frame.sprites.clear();
    for (entity, sprite, global) in &sprites {
        let (image, missing) = match &sprite.image {
            None => (0, false),
            Some(reference) => match server.resolve(reference) {
                None => (0, true),
                Some(id) => {
                    server.request(id, &mut images);
                    if images.get(id).is_some() {
                        (id.0, false)
                    } else if matches!(server.state(id), Some(LoadState::Failed(_))) {
                        (0, true)
                    } else {
                        continue;
                    }
                }
            },
        };
        let x_axis = global.rotation * Vec3::X;
        let axis = glam::Vec2::new(x_axis.x, x_axis.y).normalize_or(glam::Vec2::X);
        let mut position = global.translation;
        if view.pixel_perfect {
            position.x = position.x.round();
            position.y = position.y.round();
        }
        frame.sprites.push(SpriteData {
            center: relative(position, camera),
            size: sprite.size.to_array(),
            scale: [global.scale.x, global.scale.y],
            axis: axis.to_array(),
            anchor: sprite.anchor.to_array(),
            color: sprite.color.to_array(),
            flip_x: sprite.flip_x,
            sort: layers.key(&sprite.layer, sprite.order, global.translation),
            rect: [sprite.rect.x, sprite.rect.y, sprite.rect.w, sprite.rect.h],
            image,
            missing,
            slice: [
                sprite.slice.left,
                sprite.slice.right,
                sprite.slice.top,
                sprite.slice.bottom,
            ],
            entity,
            fx: NO_FX,
        });
    }
    // z가 작은 것부터, 같은 z면 이미지끼리 모아 그리기 호출을 줄인다.
    frame
        .sprites
        .sort_by(|a, b| a.sort.draw_cmp(&b.sort).then(a.image.cmp(&b.image)));

    frame.lines.clear();
    let camera_2d = camera.truncate();
    debug.for_each_segment(|from, to, color| {
        let rel = |p: glam::DVec2| relative((p - camera_2d).extend(0.0), DVec3::ZERO);
        frame.lines.push((rel(from), rel(to), color.to_array()));
    });
}

/// 노멀맵 이미지를 요청하고 그 번호를 돌려준다.
fn normal_map(
    world: &World,
    entity: Entity,
    server: Option<&mut AssetServer>,
    images: Option<&mut Assets<Image>>,
) -> Option<u64> {
    let normal = world.get::<SpriteNormalMap>(entity)?;
    let (server, images) = (server?, images?);
    let id = server.resolve(&normal.image)?;
    server.request(id, images);
    Some(id.0)
}

/// 효과·머티리얼·마스크가 붙은 스프라이트의 값과 쓰는 셰이더를 모은다 (`extract` 뒤).
pub(crate) fn extract_fx(world: &mut World) {
    let Some(mut frame) = world.remove_resource::<ExtractedFrame>() else {
        return;
    };
    frame.fx.clear();
    frame.shaders.clear();
    frame.normal_sprites.clear();
    let mut images = world.remove_resource::<Assets<Image>>();
    #[expect(
        clippy::cast_possible_truncation,
        reason = "셰이더에 넘기는 시간은 f32 정밀도면 충분하다"
    )]
    let time = world
        .resource::<engine_time::Time>()
        .map_or(0.0, |t| t.elapsed_secs() as f32);
    let mut cache = world.remove_resource::<ShaderCache>().unwrap_or_default();
    let mut server = world.remove_resource::<AssetServer>();
    if let Some(server) = server.as_mut() {
        for id in server.take_changed("shader") {
            cache.entries.remove(&id.0);
        }
    }
    let mut used: Vec<u64> = Vec::new();
    for i in 0..frame.sprites.len() {
        let entity = frame.sprites[i].entity;
        if let Some(id) = normal_map(world, entity, server.as_mut(), images.as_mut()) {
            frame.normal_sprites.push((i, id));
        }
        let effects = world.get::<SpriteEffects>(entity).cloned();
        let material = world.get::<SpriteMaterial>(entity).cloned();
        let is_mask = world.has::<SpriteMask>(entity);
        if effects.is_none() && material.is_none() && !is_mask {
            continue;
        }
        let e = effects.unwrap_or_default();
        let mut fx = FxData {
            flash: [e.flash_color.r, e.flash_color.g, e.flash_color.b, e.flash],
            outline: [
                e.outline_color.r,
                e.outline_color.g,
                e.outline_color.b,
                e.outline.max(0.0),
            ],
            dissolve: [
                e.dissolve_edge.r,
                e.dissolve_edge.g,
                e.dissolve_edge.b,
                e.dissolve.clamp(0.0, 1.0),
            ],
            extra: [time, e.outline_color.a, 0.0, 0.0],
            emissive: e.emissive,
            mask: match e.mask {
                MaskInteraction::None => 0,
                MaskInteraction::Inside => 1,
                MaskInteraction::Outside => 2,
            },
            is_mask,
            ..FxData::default()
        };
        if let (Some(m), Some(server)) = (material, server.as_mut()) {
            for (slot, v) in fx.params.iter_mut().zip(&m.params) {
                *slot = *v;
            }
            if let Some(id) = server.resolve(&m.shader) {
                fx.shader = id.0;
                if !cache.entries.contains_key(&id.0) {
                    cache.next += 1;
                    let source = server.read_text(id).map(Arc::from);
                    cache.entries.insert(
                        id.0,
                        ShaderData {
                            id: id.0,
                            revision: cache.next,
                            path: m.shader.path.clone(),
                            source,
                        },
                    );
                }
                if !used.contains(&id.0) {
                    used.push(id.0);
                }
            }
        }
        frame.sprites[i].fx = u32::try_from(frame.fx.len()).unwrap_or(NO_FX);
        frame.fx.push(fx);
    }
    for id in used {
        if let Some(shader) = cache.entries.get(&id) {
            frame.shaders.push(shader.clone());
        }
    }
    if let Some(server) = server {
        world.insert_resource(server);
    }
    if let Some(images) = images {
        world.insert_resource(images);
    }
    world.insert_resource(cache);
    world.insert_resource(frame);
}

pub(crate) fn extract_fade(
    fade: Res<engine_graphics::ScreenFade>,
    view: Res<CameraView2d>,
    blooms: Query<&Bloom2d>,
    mut frame: ResMut<ExtractedFrame>,
) {
    frame.bloom = view
        .entity
        .and_then(|e| blooms.get(e))
        .map(|b| (b.intensity.max(0.0), b.threshold.max(0.0)));
    frame.fade = (fade.alpha > 0.0).then(|| {
        let c = fade.color;
        [c.r, c.g, c.b, fade.alpha.min(1.0)]
    });
}

pub(crate) fn extract_lights(
    lighting: Query<&Lighting2d>,
    lights: Query<(&Light2d, &GlobalTransform)>,
    occluders: Query<(&LightOccluder2d, &GlobalTransform)>,
    view: Res<CameraView2d>,
    mut frame: ResMut<ExtractedFrame>,
) {
    let frame = &mut *frame;
    frame.lights2d.clear();
    frame.occluders.clear();
    frame.occluder_points.clear();
    frame.ambient2d = lighting.iter().next().map(|l| l.ambient.to_array());
    if frame.ambient2d.is_none() {
        return;
    }
    for (light, global) in &lights {
        let c = light.color.to_array();
        let k = light.intensity;
        frame.lights2d.push(Light2dData {
            center: relative(global.translation, view.position),
            radius: light.radius.max(0.0),
            color: [c[0] * k, c[1] * k, c[2] * k, 1.0],
            height: light.height.max(0.01),
            shadows: light.shadows,
        });
    }
    for (occluder, global) in &occluders {
        let center = relative(global.translation, view.position);
        let x_axis = global.rotation * Vec3::X;
        let axis = glam::Vec2::new(x_axis.x, x_axis.y).normalize_or(glam::Vec2::X);
        let scale = glam::Vec2::new(global.scale.x, global.scale.y);
        let start = u32::try_from(frame.occluder_points.len()).unwrap_or(u32::MAX);
        let corners = occluder.corners();
        for c in &corners {
            let local = *c * scale;
            frame.occluder_points.push([
                center[0] + local.x * axis.x - local.y * axis.y,
                center[1] + local.x * axis.y + local.y * axis.x,
            ]);
        }
        frame
            .occluders
            .push((start, u32::try_from(corners.len()).unwrap_or(0)));
    }
}

pub(crate) fn extract_batches(
    sprite_batches: Res<SpriteBatches>,
    view: Res<CameraView2d>,
    layers: Res<SortingLayers>,
    mut server: ResMut<AssetServer>,
    mut images: ResMut<Assets<Image>>,
    mut frame: ResMut<ExtractedFrame>,
) {
    let camera = view.position;
    frame.batches.clear();
    for batch in &sprite_batches.batches {
        let image = match &batch.image {
            None => 0,
            Some(reference) => match server.resolve(reference) {
                Some(id) => {
                    server.request(id, &mut images);
                    if images.get(id).is_none() {
                        continue;
                    }
                    id.0
                }
                None => continue,
            },
        };
        let sort = layers.key(&batch.layer, batch.order, batch.origin);
        let origin = relative(batch.origin, camera);
        for chunk in batch.chunks.iter() {
            let [lo, hi] = chunk.bounds;
            frame.batches.push(BatchData {
                key: chunk.key,
                revision: chunk.revision,
                origin,
                sort,
                image,
                sprites: Arc::clone(&chunk.sprites),
                bounds: [lo.x, lo.y, hi.x, hi.y],
            });
        }
    }
    frame.batches.sort_by(|a, b| a.sort.draw_cmp(&b.sort));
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
    for (entity, probe, global) in found.into_iter().take(crate::probe::PROBES) {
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

    use super::{ExtractedFrame, extract_3d};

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
