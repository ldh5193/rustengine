//! 클릭 판정: 화면 점 아래의 스프라이트·메시·위치 표시.

use engine_asset::{AssetServer, Assets, Image};
use engine_ecs::{Entity, World};
use engine_graphics::{Mesh3d, MeshSource, Sprite};
use engine_scene::SceneKey;
use engine_transform::GlobalTransform;
use engine_ui::egui;
use glam::{DVec2, DVec3};

use super::{Projection, ViewMode};

/// 월드 점을 엔티티의 로컬 공간으로.
fn to_local(global: &GlobalTransform, p: DVec3) -> DVec3 {
    let inv = global.rotation.as_dquat().inverse();
    let scale = global.scale.as_dvec3();
    (inv * (p - global.translation)) / scale.max(DVec3::splat(1e-9))
}

fn to_local_dir(global: &GlobalTransform, d: DVec3) -> DVec3 {
    let inv = global.rotation.as_dquat().inverse();
    (inv * d) / global.scale.as_dvec3().max(DVec3::splat(1e-9))
}

/// 씬 키가 있는 가장 가까운 조상(또는 자신) — glTF가 펼친 자식을 클릭하면 뿌리를 고른다.
fn scene_owner(world: &World, mut entity: Entity) -> Option<String> {
    for _ in 0..64 {
        if let Some(key) = world.get::<SceneKey>(entity) {
            return Some(key.key.clone());
        }
        entity = world.parent(entity)?;
    }
    None
}

/// 스프라이트가 그려지는 크기 (지정 크기 → 자른 영역 → 이미지 크기).
pub(super) fn sprite_size(world: &mut World, sprite: &Sprite) -> glam::Vec2 {
    if sprite.size != glam::Vec2::ZERO {
        return sprite.size;
    }
    if !sprite.rect.is_full() {
        return glam::Vec2::new(sprite.rect.w, sprite.rect.h);
    }
    let Some(reference) = &sprite.image else {
        return glam::Vec2::splat(32.0);
    };
    let id = world
        .resource_mut::<AssetServer>()
        .and_then(|s| s.resolve(reference));
    #[expect(clippy::cast_precision_loss, reason = "이미지 크기")]
    id.and_then(|id| {
        world
            .resource::<Assets<Image>>()
            .and_then(|a| a.get(id))
            .map(|i| glam::Vec2::new(i.width as f32, i.height as f32))
    })
    .unwrap_or(glam::Vec2::splat(32.0))
}

/// 화면 점 아래의 엔티티 키. 2D는 z가 큰 스프라이트, 3D는 가장 가까운 메시, 그림 없는 엔티티는 위치 표시 근처.
pub fn pick(world: &mut World, proj: &Projection, pos: egui::Pos2) -> Option<String> {
    let mut best: Option<(f64, Entity)> = None;
    match proj.mode {
        ViewMode::TwoD => {
            let p = proj.to_world_2d(pos);
            let p = DVec3::new(p.x, p.y, 0.0);
            let sprites: Vec<(Entity, Sprite, GlobalTransform)> = world
                .query::<(Entity, &Sprite, &GlobalTransform)>()
                .map(|(e, s, g)| (e, s.clone(), *g))
                .collect();
            for (entity, sprite, global) in sprites {
                let size = sprite_size(world, &sprite).as_dvec2();
                let local = to_local(&global, DVec3::new(p.x, p.y, global.translation.z));
                let anchor = sprite.anchor.as_dvec2();
                let min = -anchor * size;
                let max = (DVec2::ONE - anchor) * size;
                if local.x >= min.x && local.x <= max.x && local.y >= min.y && local.y <= max.y {
                    let z = global.translation.z;
                    if best.is_none_or(|(bz, _)| z > bz) {
                        best = Some((z, entity));
                    }
                }
            }
            if let Some((_, e)) = best {
                return scene_owner(world, e);
            }
        }
        ViewMode::ThreeD => {
            if let Some((_, e)) = surface(world, proj, pos) {
                return scene_owner(world, e);
            }
        }
    }
    let mut nearest: Option<(f32, String)> = None;
    let markers: Vec<(String, GlobalTransform)> = world
        .query::<(&SceneKey, &GlobalTransform)>()
        .map(|(k, g)| (k.key.clone(), *g))
        .collect();
    for (key, global) in markers {
        if let Some(screen) = proj.to_screen(global.translation) {
            let d = screen.distance(pos);
            if d < 10.0 && nearest.as_ref().is_none_or(|(bd, _)| d < *bd) {
                nearest = Some((d, key));
            }
        }
    }
    nearest.map(|(_, k)| k)
}

/// 3D: 화면 점 아래 가장 가까운 메시 표면 (월드 위치, 엔티티). glTF·생성 메시(지형)는 실제 삼각형으로.
pub fn surface(world: &mut World, proj: &Projection, pos: egui::Pos2) -> Option<(DVec3, Entity)> {
    let (origin, dir) = proj.ray(pos);
    let meshes: Vec<(Entity, MeshSource, GlobalTransform)> = world
        .query::<(Entity, &Mesh3d, &GlobalTransform)>()
        .map(|(e, m, g)| (e, m.source.clone(), *g))
        .collect();
    let mut best: Option<(f64, Entity)> = None;
    for (entity, source, global) in meshes {
        let o = to_local(&global, origin);
        let d = to_local_dir(&global, dir);
        let hit = match &source {
            MeshSource::Gltf { .. } | MeshSource::Generated { .. } => {
                mesh_data(world, &source).and_then(|m| hit_triangles(&m, o, d))
            }
            _ => hit_local(&source, o, d),
        };
        if let Some(t) = hit
            && best.is_none_or(|(bt, _)| t < bt)
        {
            best = Some((t, entity));
        }
    }
    best.map(|(t, e)| (origin + dir * t, e))
}

/// glTF 프리미티브·생성 메시의 정점 (없으면 `None`).
fn mesh_data(
    world: &mut World,
    source: &MeshSource,
) -> Option<std::sync::Arc<engine_graphics::MeshData>> {
    match source {
        MeshSource::Generated { key } => world
            .resource::<engine_graphics::GeneratedMeshes>()?
            .meshes
            .get(key)
            .map(|m| m.data.clone()),
        MeshSource::Gltf {
            asset,
            mesh,
            primitive,
        } => {
            let id = world.resource_mut::<AssetServer>()?.resolve(asset)?;
            world
                .resource::<Assets<engine_graphics::GltfModel>>()?
                .get(id)?
                .meshes
                .get(*mesh as usize)?
                .get(*primitive as usize)
                .map(|(d, _)| std::sync::Arc::new(d.clone()))
        }
        _ => None,
    }
}

/// 로컬 광선 vs 삼각형들 (양면, Möller–Trumbore). 가장 가까운 t.
#[expect(
    clippy::many_single_char_names,
    reason = "광선·삼각형 교차 공식 (o, d, a, b, c, h, s, q, u, v, t)"
)]
fn hit_triangles(mesh: &engine_graphics::MeshData, o: DVec3, d: DVec3) -> Option<f64> {
    let p = |i: u32| glam::Vec3::from(mesh.positions[i as usize]).as_dvec3();
    let mut best: Option<f64> = None;
    for tri in mesh.indices.as_chunks::<3>().0 {
        if tri.iter().any(|i| *i as usize >= mesh.positions.len()) {
            continue;
        }
        let (a, b, c) = (p(tri[0]), p(tri[1]), p(tri[2]));
        let (e1, e2) = (b - a, c - a);
        let h = d.cross(e2);
        let det = e1.dot(h);
        if det.abs() < 1e-12 {
            continue;
        }
        let inv = 1.0 / det;
        let s = o - a;
        let u = s.dot(h) * inv;
        if !(0.0..=1.0).contains(&u) {
            continue;
        }
        let q = s.cross(e1);
        let v = d.dot(q) * inv;
        if v < 0.0 || u + v > 1.0 {
            continue;
        }
        let t = e2.dot(q) * inv;
        if t > 1e-9 && best.is_none_or(|b| t < b) {
            best = Some(t);
        }
    }
    best
}

/// 로컬 공간 광선 vs 도형. 맞으면 광선 매개변수 t.
#[expect(
    clippy::many_single_char_names,
    reason = "광선 교차 공식 (o, d, t, a, b, c, r)"
)]
fn hit_local(source: &MeshSource, o: DVec3, d: DVec3) -> Option<f64> {
    match source {
        MeshSource::Cube { size } => slab(o, d, DVec3::splat(f64::from(*size) * 0.5)),
        MeshSource::Sphere { radius, .. } => {
            let r = f64::from(*radius);
            let a = d.length_squared();
            let b = o.dot(d);
            let c = o.length_squared() - r * r;
            let disc = b * b - a * c;
            if disc < 0.0 || a < 1e-12 {
                return None;
            }
            let t = (-b - disc.sqrt()) / a;
            (t > 0.0).then_some(t)
        }
        MeshSource::Plane { size } => {
            if d.y.abs() < 1e-9 {
                return None;
            }
            let t = -o.y / d.y;
            let hit = o + d * t;
            let half = f64::from(*size) * 0.5;
            (t > 0.0 && hit.x.abs() <= half && hit.z.abs() <= half).then_some(t)
        }
        // glTF·코드로 만든 메시는 1 m 상자로 근사한다.
        MeshSource::Gltf { .. } | MeshSource::Generated { .. } => slab(o, d, DVec3::splat(0.5)),
    }
}

fn slab(o: DVec3, d: DVec3, half: DVec3) -> Option<f64> {
    let mut t0 = f64::NEG_INFINITY;
    let mut t1 = f64::INFINITY;
    for i in 0..3 {
        if d[i].abs() < 1e-12 {
            if o[i].abs() > half[i] {
                return None;
            }
            continue;
        }
        let a = (-half[i] - o[i]) / d[i];
        let b = (half[i] - o[i]) / d[i];
        t0 = t0.max(a.min(b));
        t1 = t1.min(a.max(b));
    }
    (t1 >= t0.max(0.0)).then_some(t0.max(0.0))
}
