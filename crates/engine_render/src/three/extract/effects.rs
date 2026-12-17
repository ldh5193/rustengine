//! 효과: 물·GPU 파티클·반사 프로브·데칼·메시 입자·빌보드.

use engine_asset::{AssetServer, Assets, Image};
use engine_ecs::{Entity, World};
use engine_graphics::{
    AlphaMode3d, Billboards3d, Color, Decal3d, GltfModel, GpuParticles3d, LightProbeGrid3d,
    Material3d, ReflectionProbe3d,
};
use engine_transform::{DVec3, GlobalTransform, Vec3};
use glam::Mat4;

use super::{Decal3dData, Frame3d, GpuEmitterData, Grid3dData, MeshKey, Probe3dData};
use crate::three::extract::lights::fill_lights;
use crate::three::extract::mesh::generated_mesh;
use crate::three::extract::mesh::image_id;
use crate::three::extract::mesh::local_bounds;
use crate::three::extract::mesh::mesh_bounds;
use crate::three::extract::mesh::object_3d;
use crate::three::extract::mesh::relative3;

/// 빛·빌보드·메시 입자·데칼.
pub(super) fn fill_effects(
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
    three.grid = fill_grid(world, origin);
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

/// 축마다 격자점 수 상한.
const GRID_MAX: f32 = 16.0;

fn fill_grid(world: &mut World, origin: DVec3) -> Option<Grid3dData> {
    let (entity, grid, global) = world
        .query::<(Entity, &LightProbeGrid3d, &GlobalTransform)>()
        .map(|(e, g, t)| (e, g.clone(), *t))
        .next()?;
    let extent = grid.extent.max(Vec3::splat(0.01));
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "1..=16으로 자른 값이다"
    )]
    let counts = (extent * 2.0 / grid.spacing.max(0.01))
        .ceil()
        .clamp(Vec3::ONE, Vec3::splat(GRID_MAX))
        .to_array()
        .map(|c| c as u32);
    let mut h = std::collections::hash_map::DefaultHasher::new();
    std::hash::Hash::hash(
        &(
            entity.to_bits(),
            grid.revision,
            grid.bounces,
            global.translation.to_array().map(f64::to_bits),
            extent.to_array().map(f32::to_bits),
            counts,
        ),
        &mut h,
    );
    Some(Grid3dData {
        center: relative3(global.translation, origin),
        extent,
        counts,
        intensity: grid.intensity.max(0.0),
        bounces: grid.bounces.clamp(1, 8),
        key: std::hash::Hasher::finish(&h),
    })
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
