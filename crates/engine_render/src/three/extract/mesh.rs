//! 메시 물체: 메시 열쇠·경계·스키닝·LOD를 정해 그릴 물체 목록을 만든다.

use std::collections::HashMap;
use std::sync::Arc;

use engine_asset::{AssetId, AssetRef, AssetServer, Assets, Image};
use engine_ecs::{Entity, World};
use engine_graphics::SkinnedMesh;
use engine_graphics::{
    AlphaMode3d, DebugDraw, GeneratedMesh, GeneratedMeshes, GltfModel, Lod3d, Material3d, Mesh3d,
    MeshData, MeshSource, SurfaceShader3d,
};
use engine_transform::{DVec3, GlobalTransform, Vec3};
use glam::Mat4;

use crate::three::ObjectUniform;

use super::{Frame3d, MeshKey, Object3d};
use crate::shader_source::{ShaderCache, ShaderData};
use crate::three::extract::effects::fill_effects;
use crate::three::extract::lights::blend_post;
use crate::three::extract::lights::fill_camera;

pub(super) fn image_id(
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

pub(super) fn relative3(position: DVec3, camera: DVec3) -> Vec3 {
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

/// 생성 메시면 버전을 열쇠에 넣고 메시를 돌려준다 (아니거나 아직 없으면 `None`).
pub(super) fn generated_mesh(world: &World, key: &mut MeshKey) -> Option<GeneratedMesh> {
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
pub(super) fn mesh_bounds(data: &MeshData) -> [f32; 4] {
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
pub(super) fn local_bounds(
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
pub(super) fn object_3d(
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
            custom: [[0.0; 4]; 4],
        },
        textures,
        blend: m.alpha_mode == AlphaMode3d::Blend,
        double_sided: m.double_sided,
        depth: model.w_axis.truncate().length(),
        bounds: [0.0, 0.0, 0.0, -1.0],
        skinned,
        generated: None,
        shader: 0,
    }
}

/// 물체에 붙은 사용자 표면 셰이더를 읽어 번호와 매개변수를 물체에 넣는다.
fn apply_shader(
    world: &mut World,
    entity: Entity,
    server: &mut AssetServer,
    (object, shaders): (&mut Object3d, &mut Vec<ShaderData>),
) {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "셰이더 위상용: 한 시간 주기로 접어 f32 정밀도를 지킨다"
    )]
    let time = world
        .resource::<engine_time::Time>()
        .map_or(0.0, |t| t.elapsed_secs().rem_euclid(3600.0)) as f32;
    let Some(custom) = world.get::<SurfaceShader3d>(entity) else {
        return;
    };
    let Some(id) = server.resolve(&custom.shader) else {
        return;
    };
    for (slot, v) in object
        .uniform
        .custom
        .as_flattened_mut()
        .iter_mut()
        .zip(custom.params.iter().take(8))
    {
        *slot = *v;
    }
    object.uniform.custom[2][0] = time;
    object.shader = id.0;
    if shaders.iter().all(|s| s.id != id.0) {
        let path = custom.shader.path.clone();
        let mut cache = world.remove_resource::<ShaderCache>().unwrap_or_default();
        shaders.push(cache.load(server, id, &path).clone());
        world.insert_resource(cache);
    }
}

pub(super) fn fill_3d(
    world: &mut World,
    three: &mut Frame3d,
    server: &mut AssetServer,
    images: &mut Assets<Image>,
    models: &Assets<GltfModel>,
) {
    three.objects.clear();
    three.shaders.clear();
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
        apply_shader(world, entity, server, (&mut object, &mut three.shaders));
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
