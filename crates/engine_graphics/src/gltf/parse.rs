//! glTF 파일 해석: 버퍼·메시·스킨·애니메이션·이미지·머티리얼을 읽는다.

use std::path::Path;

use engine_transform::Vec3;

use crate::MeshData;

use super::{
    ChannelPath, GltfAnimation, GltfChannel, GltfImage, GltfMaterial, GltfModel, GltfNode, GltfSkin,
};

pub(super) fn base64(text: &str) -> Result<Vec<u8>, String> {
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
