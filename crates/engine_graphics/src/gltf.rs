//! glTF 2.0 읽기: `.gltf`/`.glb` → 메시·머티리얼·이미지·노드 계층, [`GltfScene`] 펼치기.

use std::path::Path;

use engine_asset::{AssetId, AssetRef, AssetServer, Assets, Filter, Image, ImageSettings};
use engine_ecs::{Component, Entity, Name, World};
use engine_reflect::Reflect;
use engine_scene::Transient;
use engine_transform::{DVec3, Quat, Transform, Vec3};

use crate::{Color, Material3d, Mesh3d, MeshData, MeshSource};

/// 읽은 glTF 파일 하나.
#[derive(Debug, Clone, Default)]
pub struct GltfModel {
    /// 메시마다 프리미티브들: (메시 데이터, 머티리얼 번호)
    pub meshes: Vec<Vec<(MeshData, Option<usize>)>>,
    /// 머티리얼
    pub materials: Vec<GltfMaterial>,
    /// 이미지 (RGBA8). 하위 에셋 `<uid>#image<n>`
    pub images: Vec<GltfImage>,
    /// 노드
    pub nodes: Vec<GltfNode>,
    /// 기본 씬의 뿌리 노드들
    pub roots: Vec<usize>,
    /// 스킨 (뼈 목록과 역바인드 행렬)
    pub skins: Vec<GltfSkin>,
    /// 애니메이션 클립
    pub animations: Vec<GltfAnimation>,
    /// 다시 읽을 때마다 증가
    pub version: u32,
}

/// 이미지.
#[derive(Debug, Clone)]
pub struct GltfImage {
    /// 너비
    pub width: u32,
    /// 높이
    pub height: u32,
    /// 픽셀
    pub rgba: Vec<u8>,
    /// 색 이미지(기본색·발광)인지
    pub srgb: bool,
}

/// 노드 (변환 + 메시 + 자식).
#[derive(Debug, Clone)]
pub struct GltfNode {
    /// 이름
    pub name: String,
    /// 위치
    pub translation: [f32; 3],
    /// 회전 (x, y, z, w)
    pub rotation: [f32; 4],
    /// 크기
    pub scale: [f32; 3],
    /// 메시 번호
    pub mesh: Option<usize>,
    /// 스킨 번호 (메시가 뼈를 따라 휜다)
    pub skin: Option<usize>,
    /// 자식 노드들
    pub children: Vec<usize>,
}

impl GltfNode {
    /// 쉬는 자세 (위치, 회전, 크기).
    #[must_use]
    pub fn rest(&self) -> (Vec3, Quat, Vec3) {
        (
            Vec3::from(self.translation),
            Quat::from_array(self.rotation),
            Vec3::from(self.scale),
        )
    }
}

/// 스킨: 뼈 노드들과 바인드 자세의 역행렬 (열 우선).
#[derive(Debug, Clone, Default)]
pub struct GltfSkin {
    /// 뼈 노드 번호
    pub joints: Vec<usize>,
    /// 뼈마다 역바인드 행렬
    pub inverse_bind: Vec<[[f32; 4]; 4]>,
}

/// 애니메이션 채널이 바꾸는 값.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelPath {
    /// 위치
    Translation,
    /// 회전 (사원수 x, y, z, w)
    Rotation,
    /// 크기
    Scale,
}

/// 노드 하나의 값 하나를 시간에 따라 바꾼다.
#[derive(Debug, Clone)]
pub struct GltfChannel {
    /// 대상 노드
    pub node: usize,
    /// 바꾸는 값
    pub path: ChannelPath,
    /// 키 시간 (초, 오름차순)
    pub times: Vec<f32>,
    /// 키 값 (위치·크기는 앞 3개만)
    pub values: Vec<[f32; 4]>,
    /// 계단 보간 (아니면 선형·구면 선형)
    pub step: bool,
}

/// 애니메이션 클립.
#[derive(Debug, Clone, Default)]
pub struct GltfAnimation {
    /// 이름 (없으면 `anim<n>`)
    pub name: String,
    /// 길이 (초, 가장 늦은 키)
    pub duration: f32,
    /// 채널
    pub channels: Vec<GltfChannel>,
}

/// glTF metallic-roughness 머티리얼 (텍스처는 이미지 번호).
#[derive(Debug, Clone)]
pub struct GltfMaterial {
    /// 이름
    pub name: String,
    /// 기본색 (선형)
    pub base_color: [f32; 4],
    /// 기본색 이미지
    pub base_image: Option<usize>,
    /// 금속성
    pub metallic: f32,
    /// 거칠기
    pub roughness: f32,
    /// 금속성·거칠기 이미지
    pub mr_image: Option<usize>,
    /// 발광 (선형)
    pub emissive: [f32; 3],
    /// 발광 세기 (`KHR_materials_emissive_strength`)
    pub emissive_strength: f32,
    /// 조명 없음 (`KHR_materials_unlit`)
    pub unlit: bool,
    /// 노멀 맵 이미지와 세기
    pub normal_image: Option<(usize, f32)>,
    /// 차폐 이미지와 세기
    pub occlusion_image: Option<(usize, f32)>,
    /// 발광 이미지
    pub emissive_image: Option<usize>,
    /// 투명도 처리와 기준 알파
    pub alpha: (crate::AlphaMode3d, f32),
    /// 양면
    pub double_sided: bool,
}

fn base64(text: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let mut acc: u32 = 0;
    let mut bits = 0;
    for c in text.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b' ' | b'\n' | b'\r' | b'\t' => continue,
            other => return Err(format!("base64에 쓸 수 없는 글자 {}", char::from(other))),
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(u8::try_from((acc >> bits) & 0xff).unwrap_or(0));
        }
    }
    Ok(out)
}

fn load_uri(uri: &str, base: &Path) -> Result<Vec<u8>, String> {
    if let Some(rest) = uri.strip_prefix("data:") {
        let (_, data) = rest
            .split_once(";base64,")
            .ok_or_else(|| "base64가 아닌 data URI".to_owned())?;
        return base64(data);
    }
    let path = base.join(uri.replace("%20", " "));
    engine_platform::fs::read_bytes(&path).map_err(|e| format!("{}: {e}", path.display()))
}

/// 바이트(`.gltf` JSON 또는 `.glb`)를 읽는다. `base`는 외부 파일을 찾을 폴더.
///
/// # Errors
/// 형식 오류, 빠진 버퍼 등.
pub fn parse_gltf(bytes: &[u8], base: &Path) -> Result<GltfModel, String> {
    let gltf = gltf::Gltf::from_slice(bytes).map_err(|e| e.to_string())?;
    let mut buffers: Vec<Vec<u8>> = Vec::new();
    for buffer in gltf.buffers() {
        buffers.push(match buffer.source() {
            gltf::buffer::Source::Bin => gltf
                .blob
                .clone()
                .ok_or_else(|| "GLB 바이너리 덩어리가 없음".to_owned())?,
            gltf::buffer::Source::Uri(uri) => load_uri(uri, base)?,
        });
    }
    let mut model = GltfModel {
        images: read_images(&gltf, &buffers, base)?,
        materials: read_materials(&gltf),
        ..GltfModel::default()
    };
    for mesh in gltf.meshes() {
        let mut primitives = Vec::new();
        for primitive in mesh.primitives() {
            if primitive.mode() != gltf::mesh::Mode::Triangles {
                tracing::warn!(mesh = mesh.index(), "삼각형이 아닌 프리미티브는 건너뜀");
                continue;
            }
            let reader = primitive.reader(|b| buffers.get(b.index()).map(Vec::as_slice));
            let positions: Vec<[f32; 3]> = reader
                .read_positions()
                .ok_or_else(|| format!("메시 {}: 위치가 없음", mesh.index()))?
                .collect();
            let indices: Vec<u32> = reader.read_indices().map_or_else(
                || (0..u32::try_from(positions.len()).unwrap_or(0)).collect(),
                |i| i.into_u32().collect(),
            );
            let normals: Vec<[f32; 3]> = reader
                .read_normals()
                .map_or_else(|| smooth_normals(&positions, &indices), Iterator::collect);
            let uvs: Vec<[f32; 2]> = reader.read_tex_coords(0).map_or_else(
                || vec![[0.0; 2]; positions.len()],
                |t| t.into_f32().collect(),
            );
            let joints: Vec<[u16; 4]> = reader
                .read_joints(0)
                .map_or_else(Vec::new, |j| j.into_u16().collect());
            let weights: Vec<[f32; 4]> = reader
                .read_weights(0)
                .map_or_else(Vec::new, |w| w.into_f32().collect());
            let skinned = joints.len() == positions.len() && weights.len() == positions.len();
            let tangents: Vec<[f32; 4]> = reader
                .read_tangents()
                .map_or_else(Vec::new, Iterator::collect);
            let data = MeshData {
                tangents: if tangents.len() == positions.len() {
                    tangents
                } else {
                    Vec::new()
                },
                positions,
                normals,
                uvs,
                indices,
                joints: if skinned { joints } else { Vec::new() },
                weights: if skinned { weights } else { Vec::new() },
            };
            data.validate()
                .map_err(|e| format!("메시 {}: {e}", mesh.index()))?;
            primitives.push((data, primitive.material().index()));
        }
        model.meshes.push(primitives);
    }
    for node in gltf.nodes() {
        let (translation, rotation, scale) = node.transform().decomposed();
        model.nodes.push(GltfNode {
            name: node
                .name()
                .map_or_else(|| format!("node{}", node.index()), str::to_owned),
            translation,
            rotation,
            scale,
            mesh: node.mesh().map(|m| m.index()),
            skin: node.skin().map(|s| s.index()),
            children: node.children().map(|c| c.index()).collect(),
        });
    }
    model.skins = read_skins(&gltf, &buffers);
    model.animations = read_animations(&gltf, &buffers);
    let scene = gltf
        .default_scene()
        .or_else(|| gltf.scenes().next())
        .ok_or_else(|| "씬이 없음".to_owned())?;
    model.roots = scene.nodes().map(|n| n.index()).collect();
    Ok(model)
}

fn read_skins(gltf: &gltf::Gltf, buffers: &[Vec<u8>]) -> Vec<GltfSkin> {
    gltf.skins()
        .map(|skin| {
            let joints: Vec<usize> = skin.joints().map(|j| j.index()).collect();
            let reader = skin.reader(|b| buffers.get(b.index()).map(Vec::as_slice));
            let identity = [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ];
            let mut inverse_bind: Vec<[[f32; 4]; 4]> = reader
                .read_inverse_bind_matrices()
                .map_or_else(Vec::new, Iterator::collect);
            inverse_bind.resize(joints.len(), identity);
            GltfSkin {
                joints,
                inverse_bind,
            }
        })
        .collect()
}

fn read_animations(gltf: &gltf::Gltf, buffers: &[Vec<u8>]) -> Vec<GltfAnimation> {
    use gltf::animation::util::ReadOutputs;
    gltf.animations()
        .map(|animation| {
            let mut clip = GltfAnimation {
                name: animation
                    .name()
                    .map_or_else(|| format!("anim{}", animation.index()), str::to_owned),
                ..GltfAnimation::default()
            };
            for channel in animation.channels() {
                let reader = channel.reader(|b| buffers.get(b.index()).map(Vec::as_slice));
                let Some(times) = reader.read_inputs().map(Iterator::collect::<Vec<f32>>) else {
                    continue;
                };
                let (path, values): (ChannelPath, Vec<[f32; 4]>) = match reader.read_outputs() {
                    Some(ReadOutputs::Translations(v)) => (
                        ChannelPath::Translation,
                        v.map(|[x, y, z]| [x, y, z, 0.0]).collect(),
                    ),
                    Some(ReadOutputs::Rotations(r)) => {
                        (ChannelPath::Rotation, r.into_f32().collect())
                    }
                    Some(ReadOutputs::Scales(v)) => (
                        ChannelPath::Scale,
                        v.map(|[x, y, z]| [x, y, z, 0.0]).collect(),
                    ),
                    _ => continue,
                };
                let interpolation = channel.sampler().interpolation();
                // 3차 스플라인은 (들어오는 접선, 값, 나가는 접선) 셋씩이라 값만 남긴다.
                let values = if interpolation == gltf::animation::Interpolation::CubicSpline {
                    values.chunks(3).filter_map(|c| c.get(1).copied()).collect()
                } else {
                    values
                };
                if values.len() != times.len() || times.is_empty() {
                    continue;
                }
                clip.duration = clip.duration.max(times.last().copied().unwrap_or(0.0));
                clip.channels.push(GltfChannel {
                    node: channel.target().node().index(),
                    path,
                    times,
                    values,
                    step: interpolation == gltf::animation::Interpolation::Step,
                });
            }
            clip
        })
        .collect()
}

fn read_images(
    gltf: &gltf::Gltf,
    buffers: &[Vec<u8>],
    base: &Path,
) -> Result<Vec<GltfImage>, String> {
    let mut images = Vec::new();
    let mut color_images = Vec::new();
    for material in gltf.materials() {
        let pbr = material.pbr_metallic_roughness();
        if let Some(info) = pbr.base_color_texture() {
            color_images.push(info.texture().source().index());
        }
        if let Some(info) = material.emissive_texture() {
            color_images.push(info.texture().source().index());
        }
    }
    for image in gltf.images() {
        let data = match image.source() {
            gltf::image::Source::View { view, .. } => buffers
                .get(view.buffer().index())
                .and_then(|b| b.get(view.offset()..view.offset() + view.length()))
                .map(<[u8]>::to_vec)
                .ok_or_else(|| "이미지 버퍼 범위 밖".to_owned())?,
            gltf::image::Source::Uri { uri, .. } => load_uri(uri, base)?,
        };
        let (width, height, rgba) = engine_asset::decode_png(data).unwrap_or_else(|error| {
            tracing::warn!(image = image.index(), %error, "glTF 이미지를 읽을 수 없음 (PNG만) — 흰색으로");
            (1, 1, vec![255; 4])
        });
        images.push(GltfImage {
            width,
            height,
            rgba,
            srgb: color_images.contains(&image.index()),
        });
    }
    Ok(images)
}

fn read_materials(gltf: &gltf::Gltf) -> Vec<GltfMaterial> {
    let mut materials = Vec::new();
    for material in gltf.materials() {
        let pbr = material.pbr_metallic_roughness();
        let [r, g, b] = material.emissive_factor();
        materials.push(GltfMaterial {
            name: material.name().unwrap_or_default().to_owned(),
            base_color: pbr.base_color_factor(),
            base_image: pbr
                .base_color_texture()
                .map(|t| t.texture().source().index()),
            metallic: pbr.metallic_factor(),
            roughness: pbr.roughness_factor(),
            mr_image: pbr
                .metallic_roughness_texture()
                .map(|t| t.texture().source().index()),
            emissive: [r, g, b],
            emissive_strength: material.emissive_strength().unwrap_or(1.0),
            unlit: material.unlit(),
            normal_image: material
                .normal_texture()
                .map(|t| (t.texture().source().index(), t.scale())),
            occlusion_image: material
                .occlusion_texture()
                .map(|t| (t.texture().source().index(), t.strength())),
            emissive_image: material
                .emissive_texture()
                .map(|t| t.texture().source().index()),
            alpha: (
                match material.alpha_mode() {
                    gltf::material::AlphaMode::Opaque => crate::AlphaMode3d::Opaque,
                    gltf::material::AlphaMode::Mask => crate::AlphaMode3d::Mask,
                    gltf::material::AlphaMode::Blend => crate::AlphaMode3d::Blend,
                },
                material.alpha_cutoff().unwrap_or(0.5),
            ),
            double_sided: material.double_sided(),
        });
    }
    materials
}

fn smooth_normals(positions: &[[f32; 3]], indices: &[u32]) -> Vec<[f32; 3]> {
    let mut sums = vec![Vec3::ZERO; positions.len()];
    let (triangles, _) = indices.as_chunks::<3>();
    for tri in triangles {
        let [a, b, c] = [tri[0], tri[1], tri[2]].map(|i| i as usize);
        let (Some(pa), Some(pb), Some(pc)) = (positions.get(a), positions.get(b), positions.get(c))
        else {
            continue;
        };
        let face = (Vec3::from(*pb) - Vec3::from(*pa)).cross(Vec3::from(*pc) - Vec3::from(*pa));
        for i in [a, b, c] {
            sums[i] += face;
        }
    }
    sums.into_iter()
        .map(|n| n.normalize_or(Vec3::Y).to_array())
        .collect()
}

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
) -> Result<(), String> {
    let (bytes, path) = server.read_bytes(id)?;
    let base = path
        .parent()
        .map_or_else(std::path::PathBuf::new, Path::to_path_buf);
    let mut model = parse_gltf(&bytes, &base)?;
    model.version = models.get(id).map_or(1, |m| m.version + 1);
    let uid = server
        .entry(id)
        .map(|e| e.uid.clone())
        .ok_or_else(|| "색인에 없는 에셋".to_owned())?;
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
struct Placed {
    nodes: Vec<Option<Entity>>,
    parts: Vec<(usize, Entity)>,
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

struct NodeSpawn<'a> {
    model: &'a GltfModel,
    root: Entity,
    reference: &'a AssetRef,
    uid: &'a str,
}

fn spawn_node(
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

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use engine_asset::LoadMode;
    use engine_scene::TypeRegistry;

    use super::*;

    fn assets() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets")
    }

    fn lantern_bytes() -> Vec<u8> {
        engine_platform::fs::read_bytes(&assets().join("models/lantern.gltf")).unwrap()
    }

    fn check_lantern(model: &GltfModel) {
        assert_eq!(model.meshes.len(), 2);
        assert_eq!(model.meshes[0][0].0.indices.len(), 36, "상자");
        assert_eq!(
            model.meshes[1][0].0.vertex_count(),
            24,
            "팔면체 (면마다 정점 3개)"
        );
        let names: Vec<&str> = model.nodes.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["Lantern", "Base", "Glow"]);
        assert_eq!(model.roots, [0]);
        assert_eq!(model.nodes[0].children, [1, 2]);
        assert!((model.nodes[2].translation[1] - 0.85).abs() < 1e-6);
        let ember = &model.materials[1];
        assert_eq!(
            (ember.name.as_str(), ember.emissive_strength),
            ("Ember", 40.0)
        );
        assert_eq!(model.materials[0].base_image, Some(0));
        assert_eq!(model.materials[0].mr_image, Some(1));
        let srgb: Vec<bool> = model.images.iter().map(|i| i.srgb).collect();
        assert_eq!(srgb, [true, false], "기본색 = sRGB, 금속성·거칠기 = 데이터");
        assert_eq!(
            (model.images[0].width, model.images[0].rgba.len()),
            (8, 8 * 8 * 4)
        );
    }

    #[test]
    fn parses_gltf_with_data_uris() {
        check_lantern(&parse_gltf(&lantern_bytes(), &assets().join("models")).unwrap());
    }

    #[test]
    fn parses_glb_container() {
        let mut doc: serde_json::Value = serde_json::from_slice(&lantern_bytes()).unwrap();
        let uri = doc["buffers"][0]["uri"].as_str().unwrap().to_owned();
        let bin = base64(uri.split_once(',').unwrap().1).unwrap();
        doc["buffers"][0].as_object_mut().unwrap().remove("uri");
        let mut json = serde_json::to_vec(&doc).unwrap();
        while !json.len().is_multiple_of(4) {
            json.push(b' ');
        }
        let mut bin = bin;
        while !bin.len().is_multiple_of(4) {
            bin.push(0);
        }
        let total = 12 + 8 + json.len() + 8 + bin.len();
        let mut glb = Vec::new();
        glb.extend_from_slice(b"glTF");
        glb.extend_from_slice(&2u32.to_le_bytes());
        glb.extend_from_slice(&u32::try_from(total).unwrap().to_le_bytes());
        glb.extend_from_slice(&u32::try_from(json.len()).unwrap().to_le_bytes());
        glb.extend_from_slice(b"JSON");
        glb.extend_from_slice(&json);
        glb.extend_from_slice(&u32::try_from(bin.len()).unwrap().to_le_bytes());
        glb.extend_from_slice(b"BIN ");
        glb.extend_from_slice(&bin);
        check_lantern(&parse_gltf(&glb, Path::new(".")).unwrap());
    }

    #[test]
    fn rejects_broken_files() {
        assert!(parse_gltf(b"{ not json", Path::new(".")).is_err());
        let missing = br#"{"asset":{"version":"2.0"},"buffers":[{"byteLength":4,"uri":"nope.bin"}],"scenes":[{"nodes":[]}]}"#;
        assert!(
            parse_gltf(missing, Path::new("."))
                .unwrap_err()
                .contains("nope.bin")
        );
    }

    #[test]
    fn expands_into_transient_children() {
        let mut world = World::new();
        world.insert_resource(AssetServer::new(assets(), LoadMode::Sync, false));
        world.insert_resource(Assets::<Image>::default());
        world.insert_resource(Assets::<GltfModel>::default());
        let mut registry = TypeRegistry::new();
        registry
            .register::<GltfScene>()
            .register::<Mesh3d>()
            .register::<Material3d>()
            .register::<Transform>();
        world.insert_resource(registry);
        world.spawn((
            Name::new("Lamp"),
            Transform::default(),
            GltfScene {
                asset: AssetRef::path("models/lantern.gltf"),
            },
        ));
        expand_gltf_scenes(&mut world);
        expand_gltf_scenes(&mut world);
        let parts = world.query::<&GltfPart>().count();
        assert_eq!(parts, 5, "Lantern, Base, Base#0, Glow, Glow#0");
        let meshes: Vec<MeshSource> = world.query::<&Mesh3d>().map(|m| m.source.clone()).collect();
        assert_eq!(meshes.len(), 2);
        let texture = world
            .query::<&Material3d>()
            .find_map(|m| m.base_color_texture.clone())
            .unwrap();
        assert!(texture.path.ends_with("lantern.gltf#image0"), "{texture:?}");
        let id = world
            .resource_mut::<AssetServer>()
            .unwrap()
            .resolve(&texture)
            .unwrap();
        let image = world.resource::<Assets<Image>>().unwrap().get(id).unwrap();
        assert!(image.settings.srgb);
        let text = engine_scene::save_scene(&world).unwrap();
        assert!(
            text.contains("GltfScene") && !text.contains("Glow"),
            "{text}"
        );
    }

    #[test]
    fn cyclic_node_graph_is_skipped() {
        let node = |name: &str, children: Vec<usize>| GltfNode {
            name: name.to_owned(),
            translation: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [1.0; 3],
            mesh: None,
            skin: None,
            children,
        };
        let model = GltfModel {
            nodes: vec![node("A", vec![1]), node("B", vec![0]), node("C", vec![2])],
            roots: vec![0, 2],
            ..GltfModel::default()
        };
        let mut world = World::new();
        let root = world.spawn((Name::new("Root"), Transform::default()));
        let reference = AssetRef::path("models/cycle.gltf");
        let spawn = NodeSpawn {
            model: &model,
            root,
            reference: &reference,
            uid: "",
        };
        let mut ancestors = Vec::new();
        let mut placed = Placed {
            nodes: vec![None; 3],
            parts: Vec::new(),
        };
        for &node in &model.roots {
            spawn_node(&mut world, &spawn, node, root, &mut ancestors, &mut placed);
        }
        let mut names: Vec<String> = world
            .query::<(&Name, &GltfPart)>()
            .map(|(n, _)| n.as_str().to_owned())
            .collect();
        names.sort();
        assert_eq!(names, ["A", "B", "C"]);
    }

    #[test]
    fn reads_skins_joint_weights_and_animation_channels() {
        let path = assets().join("models/hero.gltf");
        let bytes = engine_platform::fs::read_bytes(&path).unwrap();
        let model = parse_gltf(&bytes, path.parent().unwrap()).unwrap();
        assert_eq!(model.skins.len(), 1);
        assert_eq!(model.skins[0].joints.len(), 9);
        assert_eq!(model.skins[0].inverse_bind.len(), 9);
        let body = &model.meshes[0];
        assert!(
            body.iter()
                .all(|(m, _)| m.joints.len() == m.positions.len())
        );
        let names: Vec<&str> = model.animations.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "Idle", "Walk", "Run", "Wave", "StrafeL", "StrafeR", "Forward"
            ]
        );
        let walk = &model.animations[1];
        assert!((walk.duration - 1.0).abs() < 1e-6);
        assert!(
            walk.channels
                .iter()
                .any(|c| c.path == ChannelPath::Translation)
        );
    }

    #[test]
    fn base64_round_trip() {
        assert_eq!(base64("aGVsbG8gd29ybGQ=").unwrap(), b"hello world");
        assert_eq!(base64("AAEC/w==").unwrap(), [0, 1, 2, 255]);
        assert!(base64("a*b").is_err());
    }
}
