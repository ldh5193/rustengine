//! 메시 콜라이더: `Mesh3d`(기본 도형·glTF 프리미티브)나 펼친 glTF 모델 전체에서 `Collider3d`를 만든다.

use engine_asset::{AssetServer, Assets};
use engine_ecs::{Component, Entity, World};
use engine_graphics::{GltfModel, GltfNodes, GltfPart, Mesh3d, MeshData, MeshSource};
use engine_reflect::Reflect;
use glam::Vec3;

use crate::{Collider3d, Shape3d};

/// 이 엔티티의 `Mesh3d`, 또는 glTF 모델(`GltfScene`)이면 모든 프리미티브에 메시 콜라이더를 붙인다 (Unity `MeshCollider`).
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
#[reflect(default)]
pub struct MeshCollider3d {
    /// 볼록 껍질 (동적 강체용). 아니면 삼각형 메시 (지형·정적)
    pub convex: bool,
    /// 센서 (겹침만 알림)
    pub sensor: bool,
}

fn shape(data: &MeshData, convex: bool) -> Shape3d {
    let points: Vec<Vec3> = data.positions.iter().map(|p| Vec3::from(*p)).collect();
    if convex {
        Shape3d::ConvexHull { points }
    } else {
        Shape3d::TriMesh {
            vertices: points,
            indices: data.indices.clone(),
        }
    }
}

fn mesh_data(world: &mut World, source: &MeshSource, root: Option<Entity>) -> Option<MeshData> {
    match source {
        MeshSource::Cube { size } => Some(MeshData::cube(*size)),
        MeshSource::Sphere { radius, segments } => Some(MeshData::sphere(*radius, *segments)),
        MeshSource::Plane { size } => Some(MeshData::plane(*size)),
        MeshSource::Generated { key } => world
            .resource::<engine_graphics::GeneratedMeshes>()?
            .meshes
            .get(key)
            .map(|m| (*m.data).clone()),
        MeshSource::Gltf {
            asset,
            mesh,
            primitive,
        } => {
            let id = match root.and_then(|r| world.get::<GltfNodes>(r)) {
                Some(nodes) => nodes.asset,
                None => world.resource_mut::<AssetServer>()?.resolve(asset)?,
            };
            world
                .resource::<Assets<GltfModel>>()?
                .get(id)?
                .meshes
                .get(*mesh as usize)?
                .get(*primitive as usize)
                .map(|(d, _)| d.clone())
        }
    }
}

/// 콜라이더가 아직 없는 대상에 메시 콜라이더를 만든다 (다시 펼친 glTF 조각도).
pub(crate) fn build_mesh_colliders(world: &mut World) {
    let owners: Vec<(Entity, MeshCollider3d)> = world
        .query::<(Entity, &MeshCollider3d)>()
        .map(|(e, m)| (e, m.clone()))
        .collect();
    if owners.is_empty() {
        return;
    }
    let mut pending: Vec<(Entity, MeshSource, Option<Entity>, MeshCollider3d)> = Vec::new();
    for (owner, settings) in owners {
        if world.get::<GltfNodes>(owner).is_some() {
            let parts: Vec<(Entity, MeshSource)> = world
                .query::<(Entity, &GltfPart, &Mesh3d)>()
                .filter(|(_, p, _)| p.root == owner)
                .map(|(e, _, m)| (e, m.source.clone()))
                .collect();
            for (part, source) in parts {
                if world.get::<Collider3d>(part).is_none() {
                    pending.push((part, source, Some(owner), settings.clone()));
                }
            }
        } else if let Some(mesh) = world.get::<Mesh3d>(owner)
            && world.get::<Collider3d>(owner).is_none()
        {
            pending.push((owner, mesh.source.clone(), None, settings));
        }
    }
    for (entity, source, root, settings) in pending {
        let Some(data) = mesh_data(world, &source, root) else {
            continue;
        };
        let collider = Collider3d {
            shape: shape(&data, settings.convex),
            sensor: settings.sensor,
            ..Collider3d::default()
        };
        world.insert(entity, collider);
    }
}
