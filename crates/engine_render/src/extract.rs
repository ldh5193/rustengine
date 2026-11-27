//! Extract: 게임 월드 → 렌더 데이터 (설계 §4.4 "렌더 월드 분리"). UE의 `FPrimitiveSceneProxy` 생성에 해당.
//!
//! 정밀도 규칙(§4.13)을 여기서 적용한다: 위치를 **f64로 카메라 위치를 뺀 뒤** f32로 줄인다.
//! 그래서 카메라가 원점에서 아무리 멀리 있어도 화면 근처의 물체는 떨리지 않는다.

use engine_asset::{AssetRef, AssetServer, Assets, Image, LoadState};
use engine_ecs::{Entity, Query, Res, ResMut, World};
use engine_graphics::{
    AmbientLight, Camera2d, Camera3d, ClearColor, Color, DebugDraw, DirectionalLight, GltfModel,
    Material3d, Mesh3d, MeshData, MeshSource, PointLight, Sprite,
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
    pub z: f32,
    /// 이미지 번호 (`AssetId`). 0 = 단색.
    pub image: u64,
    /// 이미지를 찾거나 읽지 못함 → 자홍색으로 그린다.
    pub missing: bool,
}

/// GPU 메시 캐시 열쇠 (같은 도형·같은 크기면 한 번만 올린다).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum MeshKey {
    Cube(u32),
    Sphere(u32, u32),
    Plane(u32),
    /// (모델 에셋, 모델 버전, 메시, 프리미티브) — 파일이 바뀌면 버전이 올라 다시 올린다
    Gltf(u64, u32, u32, u32),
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
        })
    }

    /// 기본 도형의 메시 데이터.
    pub(crate) fn primitive(&self) -> Option<MeshData> {
        Some(match self {
            Self::Cube(size) => MeshData::cube(f32::from_bits(*size)),
            Self::Sphere(radius, segments) => MeshData::sphere(f32::from_bits(*radius), *segments),
            Self::Plane(size) => MeshData::plane(f32::from_bits(*size)),
            Self::Gltf(..) => return None,
        })
    }
}

/// 3D 물체 하나 (카메라 기준 행렬).
#[derive(Debug, Clone)]
pub(crate) struct Object3d {
    pub mesh: MeshKey,
    pub uniform: ObjectUniform,
    pub base_texture: u64,
    pub mr_texture: u64,
}

impl std::fmt::Debug for ObjectUniform {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ObjectUniform").finish_non_exhaustive()
    }
}

/// 3D 프레임 데이터 (카메라 기준 상대 좌표, f32).
#[derive(Debug, Default)]
pub(crate) struct Frame3d {
    /// 3D 카메라가 있다
    pub active: bool,
    /// 카메라 회전의 역 (이동 없음 — 카메라가 원점)
    pub view: Mat4,
    pub fov: f32,
    pub near: f32,
    pub exposure: f32,
    pub objects: Vec<Object3d>,
    /// (빛이 오는 쪽, 색 × lux, 그림자)
    pub suns: Vec<(Vec3, Vec3, bool)>,
    /// (카메라 기준 위치, 색 × cd, 범위)
    pub points: Vec<(Vec3, Vec3, f32)>,
    pub ambient: Vec3,
    /// 3D 디버그 선 (카메라 기준 시작, 끝, 색)
    pub lines: Vec<(Vec3, Vec3, [f32; 4])>,
}

/// 한 프레임의 렌더 데이터. 프레임마다 내용만 바꾸고 할당은 재사용한다.
#[derive(Debug, Default)]
pub(crate) struct ExtractedFrame {
    pub three: Frame3d,
    pub zoom: f32,
    pub clear: Color,
    pub sprites: Vec<SpriteData>,
    /// (시작, 끝, 색) — 카메라 기준.
    pub lines: Vec<([f32; 2], [f32; 2], [f32; 4])>,
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "카메라 기준 상대 좌표라 f32로 줄여도 화면 근처는 정밀하다 (설계 §4.13)"
)]
fn relative(position: DVec3, camera: DVec3) -> [f32; 2] {
    let d = position - camera;
    [d.x as f32, d.y as f32]
}

pub(crate) fn extract(
    sprites: Query<(&Sprite, &GlobalTransform)>,
    cameras: Query<(&Camera2d, &GlobalTransform)>,
    debug: Res<DebugDraw>,
    clear: Res<ClearColor>,
    mut server: ResMut<AssetServer>,
    mut images: ResMut<Assets<Image>>,
    mut frame: ResMut<ExtractedFrame>,
) {
    let (zoom, camera) = cameras
        .iter()
        .max_by_key(|(c, _)| c.order)
        .map_or((1.0, DVec3::ZERO), |(c, t)| {
            (c.zoom.max(1e-4), t.translation)
        });
    let frame = &mut *frame;
    frame.zoom = zoom;
    frame.clear = clear.0;
    frame.sprites.clear();
    for (sprite, global) in &sprites {
        // 이미지: UID(없으면 경로)로 찾아 요청한다. 읽는 중이면 이번 프레임은 그리지 않는다.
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
        #[expect(clippy::cast_possible_truncation, reason = "z는 그리기 순서용")]
        let z = global.translation.z as f32;
        frame.sprites.push(SpriteData {
            center: relative(global.translation, camera),
            size: sprite.size.to_array(),
            scale: [global.scale.x, global.scale.y],
            axis: axis.to_array(),
            anchor: sprite.anchor.to_array(),
            color: sprite.color.to_array(),
            flip_x: sprite.flip_x,
            z,
            image,
            missing,
        });
    }
    // 그리는 순서: z가 작은 것부터. 같은 z면 이미지끼리 모아 그리기 호출을 줄인다.
    frame
        .sprites
        .sort_by(|a, b| a.z.total_cmp(&b.z).then(a.image.cmp(&b.image)));

    frame.lines.clear();
    let camera_2d = camera.truncate();
    debug.for_each_segment(|from, to, color| {
        let rel = |p: glam::DVec2| relative((p - camera_2d).extend(0.0), DVec3::ZERO);
        frame.lines.push((rel(from), rel(to), color.to_array()));
    });
}

/// 이미지 참조 → 번호. 읽는 중이면 `None` (흰색으로 그리고 다음 프레임에 다시).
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

/// 카메라 기준 상대 좌표 (f64로 빼고 f32로 줄인다 — 카메라 근처가 정밀, §4.13).
fn relative3(position: DVec3, camera: DVec3) -> Vec3 {
    (position - camera).as_vec3()
}

/// 3D: 카메라·물체·광원. (머티리얼이 없는 메시도 있어 월드를 직접 본다.)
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

fn fill_3d(
    world: &mut World,
    three: &mut Frame3d,
    server: &mut AssetServer,
    images: &mut Assets<Image>,
    models: &Assets<GltfModel>,
) {
    three.objects.clear();
    three.suns.clear();
    three.points.clear();
    three.lines.clear();
    let Some((camera, eye)) = world
        .query::<(&Camera3d, &GlobalTransform)>()
        .max_by_key(|(c, _)| c.order)
        .map(|(c, t)| (*c, *t))
    else {
        three.active = false;
        return;
    };
    three.active = true;
    three.view = Mat4::from_quat(eye.rotation.inverse());
    three.fov = camera.fov_degrees.to_radians();
    three.near = camera.near.max(1e-4);
    three.exposure = camera.exposure();
    let origin = eye.translation;
    let found: Vec<(Entity, MeshSource, GlobalTransform)> = world
        .query::<(Entity, &Mesh3d, &GlobalTransform)>()
        .map(|(e, m, t)| (e, m.source.clone(), *t))
        .collect();
    let defaults = Material3d::default();
    for (entity, source, global) in found {
        let Some(key) = MeshKey::of(&source, server, models) else {
            continue;
        };
        let m = world.get::<Material3d>(entity).unwrap_or(&defaults).clone();
        let model = Mat4::from_scale_rotation_translation(
            global.scale,
            global.rotation,
            relative3(global.translation, origin),
        );
        let emissive = Vec3::new(m.emissive.r, m.emissive.g, m.emissive.b) * m.emissive_strength;
        three.objects.push(Object3d {
            mesh: key,
            uniform: ObjectUniform {
                model: model.to_cols_array_2d(),
                normal: model.inverse().transpose().to_cols_array_2d(),
                base_color: m.base_color.to_array(),
                emissive: emissive.extend(0.0).to_array(),
                params: [
                    m.metallic,
                    m.roughness,
                    if m.unlit { 1.0 } else { 0.0 },
                    0.0,
                ],
                _pad: [[0.0; 4]; 5],
            },
            base_texture: image_id(server, images, m.base_color_texture.as_ref()),
            mr_texture: image_id(server, images, m.metallic_roughness_texture.as_ref()),
        });
    }
    let color = |c: Color| Vec3::new(c.r, c.g, c.b);
    for (light, global) in world.query::<(&DirectionalLight, &GlobalTransform)>() {
        // 빛은 -Z로 나간다 → 표면에서 빛 쪽은 +Z
        let toward = (global.rotation * Vec3::Z).normalize_or(Vec3::Y);
        three.suns.push((
            toward,
            color(light.color) * light.illuminance,
            light.shadows,
        ));
    }
    for (light, global) in world.query::<(&PointLight, &GlobalTransform)>() {
        let candela = light.intensity / (4.0 * std::f32::consts::PI);
        three.points.push((
            relative3(global.translation, origin),
            color(light.color) * candela,
            light.range.max(0.01),
        ));
    }
    three.ambient = world
        .query::<&AmbientLight>()
        .next()
        .map_or(Vec3::ZERO, |a| color(a.color) * a.brightness);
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
    use engine_transform::{DVec3, GlobalTransform, Transform};

    use super::{ExtractedFrame, extract_3d};

    /// 정밀도 규칙 (§4.13): 카메라와 물체가 원점에서 1e7 m 떨어져 있어도, GPU로 가는 상대 위치는 원점 근처와 비트 단위로 같다.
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
        // f32로 절대 좌표를 보냈다면 1e7 근처의 간격은 1 m (= 화면에서 크게 떨림)
        assert_eq!(far, near, "1e7 m 밖에서도 같은 상대 위치");
        let _ = DVec3::ZERO;
    }
}
