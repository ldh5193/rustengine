//! `GltfScene` 펼치기: 읽은 모델의 노드를 자식 엔티티로 만들고 스킨을 묶는다.

use std::path::Path;

use engine_asset::{AssetId, AssetRef, AssetServer, Assets, Filter, Image, ImageSettings};
use engine_ecs::{Component, Entity, Name, World};
use engine_reflect::Reflect;
use engine_scene::Transient;
use engine_transform::{DVec3, Transform};

use crate::{Color, Material3d, Mesh3d, MeshSource};

use super::{GltfError, GltfMaterial, GltfModel, parse_gltf};

/// 3D 모델 파일을 씬에 놓는다: 로드되면 노드 계층을 자식 엔티티로 펼친다.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct GltfScene {
    /// `.gltf` / `.glb`
    pub asset: AssetRef,
}

/// 펼친 glTF의 노드 번호 → 엔티티. `GltfScene` 엔티티에 붙고, 애니메이션이 뼈를 찾을 때 쓴다.
#[derive(Component, Debug, Clone)]
pub struct GltfNodes {
    /// 모델 에셋
    pub asset: AssetId,
    /// 노드 번호 순서의 엔티티 (순환 등으로 펼치지 못한 노드는 `None`)
    pub entities: Vec<Option<Entity>>,
}

impl GltfNodes {
    /// 이름이 같은 노드 엔티티.
    #[must_use]
    pub fn find(&self, world: &World, name: &str) -> Option<Entity> {
        self.entities
            .iter()
            .flatten()
            .copied()
            .find(|e| world.get::<Name>(*e).is_some_and(|n| n.as_str() == name))
    }
}

/// 뼈를 따라 휘는 메시. 펼친 glTF 프리미티브에 붙는다 (렌더러가 매 프레임 정점을 옮긴다).
#[derive(Component, Debug, Clone)]
pub struct SkinnedMesh {
    /// 뼈 엔티티 (스킨의 관절 순서)
    pub joints: Vec<Entity>,
    /// 뼈마다 역바인드 행렬 (열 우선)
    pub inverse_bind: std::sync::Arc<[[[f32; 4]; 4]]>,
}

/// 펼친 자식 표시. 다시 펼칠 때 지운다.
#[derive(Component, Debug, Clone, Copy)]
pub struct GltfPart {
    /// `GltfScene`이 붙은 엔티티
    pub root: Entity,
}

#[derive(Component, Debug, Clone, Copy)]
struct Expanded {
    asset: AssetId,
    version: u32,
}

fn sub_asset(reference: &AssetRef, uid: &str, image: usize) -> AssetRef {
    AssetRef {
        uid: Some(format!("{uid}#image{image}")),
        path: format!("{}#image{image}", reference.path),
    }
}

fn load_model(
    server: &mut AssetServer,
    models: &mut Assets<GltfModel>,
    images: &mut Assets<Image>,
    id: AssetId,
) -> Result<(), GltfError> {
    let (bytes, path) = server.read_bytes(id)?;
    let base = path
        .parent()
        .map_or_else(std::path::PathBuf::new, Path::to_path_buf);
    let mut model = parse_gltf(&bytes, &base)?;
    model.version = models.get(id).map_or(1, |m| m.version + 1);
    let uid = server
        .entry(id)
        .map(|e| e.uid.clone())
        .ok_or(engine_asset::AssetError::NotIndexed)?;
    for (i, image) in model.images.iter().enumerate() {
        images.insert(
            AssetId::from_uid(&format!("{uid}#image{i}")),
            Image {
                width: image.width,
                height: image.height,
                rgba: image.rgba.clone().into(),
                settings: ImageSettings {
                    srgb: image.srgb,
                    filter: Filter::Linear,
                },
                version: model.version,
            },
        );
    }
    tracing::info!(path = %path.display(), meshes = model.meshes.len(), nodes = model.nodes.len(), images = model.images.len(), "glTF 로드");
    models.insert(id, model);
    Ok(())
}

pub(crate) fn expand_gltf_scenes(world: &mut World) {
    let loaded = world
        .resource::<Assets<GltfModel>>()
        .is_some_and(|m| !m.is_empty());
    let mut wanted: Vec<AssetRef> = Vec::new();
    for mesh in world.query::<&crate::Mesh3d>() {
        if let crate::MeshSource::Gltf { asset, .. } = &mesh.source
            && !wanted.contains(asset)
        {
            wanted.push(asset.clone());
        }
    }
    if !loaded && wanted.is_empty() && world.query::<&GltfScene>().next().is_none() {
        return;
    }
    let (Some(mut server), Some(mut models), Some(mut images)) = (
        world.remove_resource::<AssetServer>(),
        world.remove_resource::<Assets<GltfModel>>(),
        world.remove_resource::<Assets<Image>>(),
    ) else {
        return;
    };
    for id in server.take_changed("gltf") {
        if let Err(error) = load_model(&mut server, &mut models, &mut images, id) {
            tracing::error!(%error, "glTF 다시 읽기 실패");
        }
    }
    // `Mesh3d`가 직접 가리키는 모델도 읽는다 (펼치지 않음).
    for reference in wanted {
        if let Some(id) = server.resolve(&reference)
            && models.get(id).is_none()
            && let Err(error) = load_model(&mut server, &mut models, &mut images, id)
        {
            tracing::error!(%error, path = %reference.path, "glTF를 읽을 수 없음");
            models.insert(id, GltfModel::default());
        }
    }
    let roots: Vec<(Entity, AssetRef)> = world
        .query::<(Entity, &GltfScene)>()
        .map(|(e, s)| (e, s.asset.clone()))
        .collect();
    for (root, reference) in roots {
        let Some(id) = server.resolve(&reference) else {
            continue;
        };
        if models.get(id).is_none()
            && let Err(error) = load_model(&mut server, &mut models, &mut images, id)
        {
            tracing::error!(%error, path = %reference.path, "glTF를 읽을 수 없음");
            // 실패한 파일을 프레임마다 다시 읽지 않도록 빈 모델을 넣는다.
            models.insert(id, GltfModel::default());
        }
        let Some(model) = models.get(id) else {
            continue;
        };
        let current = world.get::<Expanded>(root).copied();
        if current.is_some_and(|e| e.asset == id && e.version == model.version) {
            continue;
        }
        let uid = server.entry(id).map_or_else(String::new, |e| e.uid.clone());
        despawn_parts(world, root);
        let spawn = NodeSpawn {
            model,
            root,
            reference: &reference,
            uid: &uid,
        };
        let mut ancestors = Vec::new();
        let mut placed = Placed {
            nodes: vec![None; model.nodes.len()],
            parts: Vec::new(),
        };
        for &node in &model.roots {
            spawn_node(world, &spawn, node, root, &mut ancestors, &mut placed);
        }
        bind_skins(world, model, &placed);
        world.insert(
            root,
            GltfNodes {
                asset: id,
                entities: placed.nodes,
            },
        );
        world.insert(
            root,
            Expanded {
                asset: id,
                version: model.version,
            },
        );
    }
    world.insert_resource(server);
    world.insert_resource(models);
    world.insert_resource(images);
}

fn despawn_parts(world: &mut World, root: Entity) {
    let parts: Vec<Entity> = world
        .query::<(Entity, &GltfPart)>()
        .filter(|(_, p)| p.root == root)
        .map(|(e, _)| e)
        .collect();
    for part in parts {
        world.despawn(part);
    }
}

/// 펼친 노드 엔티티와 프리미티브 엔티티 (노드 번호, 엔티티).
pub(super) struct Placed {
    pub(super) nodes: Vec<Option<Entity>>,
    pub(super) parts: Vec<(usize, Entity)>,
}

/// 스킨이 있는 노드의 프리미티브에 뼈 엔티티를 이어 준다.
fn bind_skins(world: &mut World, model: &GltfModel, placed: &Placed) {
    for &(node, part) in &placed.parts {
        let Some(skin) = model
            .nodes
            .get(node)
            .and_then(|n| n.skin)
            .and_then(|s| model.skins.get(s))
        else {
            continue;
        };
        let joints: Option<Vec<Entity>> = skin
            .joints
            .iter()
            .map(|&j| placed.nodes.get(j).copied().flatten())
            .collect();
        let Some(joints) = joints else {
            tracing::warn!(node, "glTF 스킨의 뼈를 펼치지 못해 휘지 않음");
            continue;
        };
        world.insert(
            part,
            SkinnedMesh {
                joints,
                inverse_bind: skin.inverse_bind.clone().into(),
            },
        );
    }
}

pub(super) struct NodeSpawn<'a> {
    pub(super) model: &'a GltfModel,
    pub(super) root: Entity,
    pub(super) reference: &'a AssetRef,
    pub(super) uid: &'a str,
}

pub(super) fn spawn_node(
    world: &mut World,
    spawn: &NodeSpawn<'_>,
    node: usize,
    parent: Entity,
    ancestors: &mut Vec<usize>,
    placed: &mut Placed,
) {
    let NodeSpawn {
        model,
        root,
        reference,
        uid,
    } = *spawn;
    let Some(data) = model.nodes.get(node) else {
        return;
    };
    // 깨진 파일의 순환 계층에서 스택이 넘치지 않게 한다.
    if ancestors.contains(&node) {
        tracing::warn!(
            node,
            path = %reference.path,
            "glTF 노드 계층에 순환이 있어 건너뜀"
        );
        return;
    }
    let (translation, rotation, scale) = data.rest();
    let transform = Transform {
        translation: DVec3::from(translation),
        rotation,
        scale,
    };
    let entity = world.spawn((
        Name::new(data.name.clone()),
        transform,
        GltfPart { root },
        Transient,
    ));
    if let Err(error) = world.set_parent(entity, parent) {
        tracing::warn!(%error, "glTF 노드 계층");
    }
    if let Some(slot) = placed.nodes.get_mut(node) {
        *slot = Some(entity);
    }
    if let Some(mesh) = data.mesh.and_then(|m| model.meshes.get(m).map(|p| (m, p))) {
        let (index, primitives) = mesh;
        for (primitive, (_, material)) in primitives.iter().enumerate() {
            let material = material
                .and_then(|m| model.materials.get(m))
                .map_or_else(Material3d::default, |m| to_material(m, reference, uid));
            let part = world.spawn((
                Name::new(format!("{}#{primitive}", data.name)),
                Transform::default(),
                Mesh3d {
                    source: MeshSource::Gltf {
                        asset: reference.clone(),
                        mesh: u32::try_from(index).unwrap_or(0),
                        primitive: u32::try_from(primitive).unwrap_or(0),
                    },
                },
                material,
                GltfPart { root },
                Transient,
            ));
            if let Err(error) = world.set_parent(part, entity) {
                tracing::warn!(%error, "glTF 프리미티브 계층");
            }
            placed.parts.push((node, part));
        }
    }
    ancestors.push(node);
    for &child in &data.children {
        spawn_node(world, spawn, child, entity, ancestors, placed);
    }
    ancestors.pop();
}

fn to_material(m: &GltfMaterial, reference: &AssetRef, uid: &str) -> Material3d {
    let [red, green, blue, alpha] = m.base_color;
    Material3d {
        base_color: Color::rgba(red, green, blue, alpha),
        base_color_texture: m.base_image.map(|i| sub_asset(reference, uid, i)),
        metallic: m.metallic,
        roughness: m.roughness,
        metallic_roughness_texture: m.mr_image.map(|i| sub_asset(reference, uid, i)),
        emissive: Color::rgba(m.emissive[0], m.emissive[1], m.emissive[2], 1.0),
        emissive_strength: if m.emissive.iter().all(|c| c.abs() < f32::EPSILON) {
            0.0
        } else {
            m.emissive_strength
        },
        unlit: m.unlit,
        normal_texture: m.normal_image.map(|(i, _)| sub_asset(reference, uid, i)),
        normal_scale: m.normal_image.map_or(1.0, |(_, s)| s),
        occlusion_texture: m.occlusion_image.map(|(i, _)| sub_asset(reference, uid, i)),
        occlusion_strength: m.occlusion_image.map_or(1.0, |(_, s)| s),
        emissive_texture: m.emissive_image.map(|i| sub_asset(reference, uid, i)),
        alpha_mode: m.alpha.0,
        alpha_cutoff: m.alpha.1,
        double_sided: m.double_sided,
    }
}
