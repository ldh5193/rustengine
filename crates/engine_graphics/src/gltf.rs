//! glTF 2.0 읽기 (M9 G2): `.gltf`(+ `.bin`, data URI) / `.glb` → 메시·머티리얼·이미지·노드 계층.
//!
//! 좌표계는 엔진과 같다 (오른손, Y-up, m) → 변환 없음. 이미지는 PNG만 (JPEG는 경고 후 흰색).
//! 씬에 놓기: [`GltfScene`] 컴포넌트 → 로드되면 노드마다 자식 엔티티(`Transform` + `Mesh3d` + `Material3d`)로 펼친다.
//! 펼친 자식은 `Transient`라 씬 파일에는 `GltfScene` 한 줄만 남는다 (UE: 레벨에 `StaticMesh` 액터를 놓은 것과 같은 모양).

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
    /// 이미지 (RGBA8). 하위 에셋 `<uid>#image<n>`으로 `Assets<Image>`에 들어간다
    pub images: Vec<GltfImage>,
    /// 노드
    pub nodes: Vec<GltfNode>,
    /// 기본 씬의 뿌리 노드들
    pub roots: Vec<usize>,
    /// 다시 읽을 때마다 증가 (렌더러 메시 캐시 무효화)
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
    /// 색 이미지(기본색·발광)인지 — 금속성·거칠기 같은 데이터면 false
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
    /// 자식 노드들
    pub children: Vec<usize>,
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
}

/// RFC 4648 base64 (data URI용). 공백은 건너뛴다.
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

/// URI → 바이트: `data:...;base64,...` 또는 파일 옆의 상대 경로.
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

/// 바이트(`.gltf` JSON 또는 `.glb`)를 읽는다. `base`는 외부 파일(`.bin`, 이미지)을 찾을 폴더.
///
/// # Errors
/// 형식 오류, 빠진 버퍼, 삼각형이 아닌 프리미티브만 있는 메시 등.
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
            let data = MeshData {
                positions,
                normals,
                uvs,
                indices,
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
            children: node.children().map(|c| c.index()).collect(),
        });
    }
    let scene = gltf
        .default_scene()
        .or_else(|| gltf.scenes().next())
        .ok_or_else(|| "씬이 없음".to_owned())?;
    model.roots = scene.nodes().map(|n| n.index()).collect();
    Ok(model)
}

/// 이미지들 (기본색·발광에 쓰이면 sRGB).
fn read_images(
    gltf: &gltf::Gltf,
    buffers: &[Vec<u8>],
    base: &Path,
) -> Result<Vec<GltfImage>, String> {
    let mut images = Vec::new();
    // 이미지 역할: 기본색·발광에 쓰이면 sRGB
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

/// 머티리얼들.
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
        });
    }
    materials
}

/// 법선이 없는 메시: 면 법선을 정점마다 모아 평균.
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

/// 펼친 자식 표시 (어느 뿌리에서 왔는지). 다시 펼칠 때 지운다.
#[derive(Component, Debug, Clone, Copy)]
pub struct GltfPart {
    /// `GltfScene`이 붙은 엔티티
    pub root: Entity,
}

/// 펼친 모델 버전 (같으면 다시 펼치지 않는다).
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

/// 모델을 (다시) 읽어 `Assets<GltfModel>`와 이미지 하위 에셋에 넣는다.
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

/// `Stage::Update`: `GltfScene`을 펼친다 (처음, 또는 파일이 바뀌어 버전이 오르면).
pub(crate) fn expand_gltf_scenes(world: &mut World) {
    // 할 일이 없으면 리소스를 꺼내지 않는다 (서버 빌드 빈 프레임 비용)
    let loaded = world
        .resource::<Assets<GltfModel>>()
        .is_some_and(|m| !m.is_empty());
    if !loaded && world.query::<&GltfScene>().next().is_none() {
        return;
    }
    let (Some(mut server), Some(mut models), Some(mut images)) = (
        world.remove_resource::<AssetServer>(),
        world.remove_resource::<Assets<GltfModel>>(),
        world.remove_resource::<Assets<Image>>(),
    ) else {
        return;
    };
    // 핫 리로드: 바뀐 파일은 다시 읽는다 → 버전이 올라 아래에서 다시 펼친다
    for id in server.take_changed("gltf") {
        if let Err(error) = load_model(&mut server, &mut models, &mut images, id) {
            tracing::error!(%error, "glTF 다시 읽기 실패");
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
            // 실패한 파일을 프레임마다 다시 읽지 않도록 빈 모델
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
        for &node in &model.roots {
            spawn_node(world, &spawn, node, root, &mut ancestors);
        }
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

/// 한 모델을 펼치는 동안 바뀌지 않는 것들.
struct NodeSpawn<'a> {
    model: &'a GltfModel,
    root: Entity,
    reference: &'a AssetRef,
    uid: &'a str,
}

/// 노드 하나와 그 자식들을 만든다. `ancestors`는 지금 펼치는 경로 (순환 검사용).
fn spawn_node(
    world: &mut World,
    spawn: &NodeSpawn<'_>,
    node: usize,
    parent: Entity,
    ancestors: &mut Vec<usize>,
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
    // 깨진 파일: 노드가 자기 조상을 자식으로 가지면 끝없이 내려가 스택이 넘친다
    if ancestors.contains(&node) {
        tracing::warn!(
            node,
            path = %reference.path,
            "glTF 노드 계층에 순환이 있어 건너뜀"
        );
        return;
    }
    let transform = Transform {
        translation: DVec3::from(Vec3::from(data.translation)),
        rotation: Quat::from_array(data.rotation),
        scale: Vec3::from(data.scale),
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
        }
    }
    ancestors.push(node);
    for &child in &data.children {
        spawn_node(world, spawn, child, entity, ancestors);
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

    /// 같은 내용을 GLB(JSON 덩어리 + BIN 덩어리)로 싸도 같은 결과.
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

    /// 씬에 놓으면 노드 계층이 자식으로 펼쳐지고, 씬 저장에는 `GltfScene` 한 줄만 남는다.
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
        expand_gltf_scenes(&mut world); // 두 번째는 아무것도 안 함
        let parts = world.query::<&GltfPart>().count();
        assert_eq!(parts, 5, "Lantern, Base, Base#0, Glow, Glow#0");
        let meshes: Vec<MeshSource> = world.query::<&Mesh3d>().map(|m| m.source.clone()).collect();
        assert_eq!(meshes.len(), 2);
        // 텍스처는 하위 에셋으로 찾아진다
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

    /// 깨진 파일의 순환 노드 계층(0 → 1 → 0, 2 → 2)은 스택을 넘치게 하지 않고 순환하는 자식만 건너뛴다.
    #[test]
    fn cyclic_node_graph_is_skipped() {
        let node = |name: &str, children: Vec<usize>| GltfNode {
            name: name.to_owned(),
            translation: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [1.0; 3],
            mesh: None,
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
        for &node in &model.roots {
            spawn_node(&mut world, &spawn, node, root, &mut ancestors);
        }
        let mut names: Vec<String> = world
            .query::<(&Name, &GltfPart)>()
            .map(|(n, _)| n.as_str().to_owned())
            .collect();
        names.sort();
        assert_eq!(names, ["A", "B", "C"]);
        assert_eq!(ancestors, Vec::<usize>::new());
    }

    #[test]
    fn base64_round_trip() {
        assert_eq!(base64("aGVsbG8gd29ybGQ=").unwrap(), b"hello world");
        assert_eq!(base64("AAEC/w==").unwrap(), [0, 1, 2, 255]);
        assert!(base64("a*b").is_err());
    }
}
