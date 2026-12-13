//! 2D Extract: 스프라이트·효과·조명·묶음을 카메라 기준 f32 렌더 데이터로 옮긴다.

use std::sync::Arc;

use engine_asset::{AssetServer, Assets, Image, LoadState};
use engine_ecs::{Entity, Query, Res, ResMut, World};
use engine_graphics::{
    BatchSprite, CameraView2d, ClearColor, DebugDraw, Light2d, Lighting2d, SortKey, SortingLayers,
    Sprite, SpriteBatches,
};
use engine_graphics::{
    Bloom2d, LightOccluder2d, MaskInteraction, SpriteEffects, SpriteMask, SpriteMaterial,
    SpriteNormalMap,
};
use engine_transform::{DVec3, GlobalTransform, Vec3};

use crate::extract::ExtractedFrame;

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
impl ShaderData {
    fn read(
        server: &mut AssetServer,
        id: engine_asset::AssetId,
        revision: u64,
        path: &str,
    ) -> Self {
        let source = server.read_text(id).map(Arc::from);
        Self {
            id: id.0,
            revision,
            path: path.to_owned(),
            source: source.map_err(|e| e.to_string()),
        }
    }
}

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

#[expect(
    clippy::cast_possible_truncation,
    reason = "카메라 기준 상대 좌표라 f32로 줄여도 화면 근처는 정밀하다"
)]
fn relative(position: DVec3, camera: DVec3) -> [f32; 2] {
    let d = position - camera;
    [d.x as f32, d.y as f32]
}

/// 화면 설정(줌·배경색)과 디버그 선을 옮긴다.
pub(crate) fn extract_view(
    view: Res<CameraView2d>,
    debug: Res<DebugDraw>,
    clear: Res<ClearColor>,
    mut frame: ResMut<ExtractedFrame>,
) {
    frame.zoom = view.zoom;
    frame.clear = clear.0;
    frame.lines.clear();
    let camera_2d = view.position.truncate();
    debug.for_each_segment(|from, to, color| {
        let rel = |p: glam::DVec2| relative((p - camera_2d).extend(0.0), DVec3::ZERO);
        frame.lines.push((rel(from), rel(to), color.to_array()));
    });
}

/// 스프라이트를 카메라 기준으로 옮기고 그릴 순서로 정렬한다.
pub(crate) fn extract(
    sprites: Query<(Entity, &Sprite, &GlobalTransform)>,
    view: Res<CameraView2d>,
    layers: Res<SortingLayers>,
    mut server: ResMut<AssetServer>,
    mut images: ResMut<Assets<Image>>,
    mut frame: ResMut<ExtractedFrame>,
) {
    let camera = view.position;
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
                    let data = ShaderData::read(server, id, cache.next, &m.shader.path);
                    cache.entries.insert(id.0, data);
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
