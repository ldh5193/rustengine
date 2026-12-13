//! 지형: 높이 맵·스플랫 맵 PNG → 청크 메시(생성 메시)·구운 기본색·높이장 콜라이더, 붓 편집, `terrain.*` 명령.
#![expect(
    clippy::many_single_char_names,
    reason = "격자 공식: x·z 좌표, n 한 변 정점 수, c 칸 크기, h 높이, t 지형"
)]

mod commands;
mod foliage;

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use engine_app::{App, Plugin, Stage};
use engine_asset::{AssetId, AssetRef, AssetServer, Assets, Filter, Image, ImageSettings};
use engine_command::CommandAppExt;
use engine_ecs::{Component, Entity, World};
use engine_graphics::{
    Color, GeneratedMeshes, Lod3d, LodLevel, Material3d, Mesh3d, MeshData, MeshSource,
};
use engine_reflect::Reflect;
use engine_scene::{SceneAppExt, Transient};
use engine_transform::Transform;
use glam::{Vec2, Vec3};

pub use commands::{TerrainFlatten, TerrainHeight, TerrainPaint, TerrainRaise, TerrainSave};
pub use foliage::{
    FoliageInstance, FoliageLayer, FoliageState, TerrainFoliage, TerrainFoliageStatus,
};

/// 지형 레이어 (스플랫 맵의 R·G·B·A 순서).
#[derive(Reflect, Debug, Clone, PartialEq)]
#[reflect(default)]
pub struct TerrainLayer {
    /// 색 (선형, 텍스처에 곱함)
    pub color: Color,
    /// 반복 텍스처 (sRGB)
    pub texture: Option<AssetRef>,
    /// 텍스처 한 장이 덮는 길이 (m)
    pub tiling: f32,
}

impl Default for TerrainLayer {
    fn default() -> Self {
        Self {
            color: Color::WHITE,
            texture: None,
            tiling: 4.0,
        }
    }
}

/// 지형. 엔티티 위치 = 지형의 (최소 x, 최소 z) 모서리, 높이 0.
/// 높이 맵(회색 PNG, 16비트 권장) × `height`가 높이, 스플랫 맵(RGBA)이 레이어 넷의 비율.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
#[reflect(default)]
pub struct Terrain {
    /// x·z 크기 (m)
    pub size: Vec2,
    /// 높이 맵 1.0의 높이 (m)
    pub height: f32,
    /// 한 변 정점 수 (높이 맵이 있으면 그 크기)
    pub resolution: u32,
    /// 청크 한 변 칸 수
    pub chunk: u32,
    /// 높이 맵 (회색 PNG)
    pub heightmap: Option<AssetRef>,
    /// 스플랫 맵 (RGBA PNG, 비면 첫 레이어만)
    pub splatmap: Option<AssetRef>,
    /// 레이어 (4개까지)
    pub layers: Vec<TerrainLayer>,
    /// 구운 기본색 이미지 한 변 (픽셀)
    pub albedo_size: u32,
    /// 거칠기
    pub roughness: f32,
    /// 이 거리(m)부터 청크를 성기게 (두 배 거리에서 한 번 더, 0 = LOD 끔)
    pub lod_distance: f32,
    /// 실행 중 높이·비율 (저장하지 않음, 파일은 `terrain.save`)
    #[reflect(skip)]
    pub data: TerrainData,
}

impl Default for Terrain {
    fn default() -> Self {
        Self {
            size: Vec2::splat(100.0),
            height: 20.0,
            resolution: 129,
            chunk: 32,
            heightmap: None,
            splatmap: None,
            layers: vec![TerrainLayer::default()],
            albedo_size: 512,
            roughness: 0.9,
            lod_distance: 48.0,
            data: TerrainData::default(),
        }
    }
}

/// 실행 중 지형 값.
#[derive(Debug, Clone, Default)]
pub struct TerrainData {
    /// 한 변 정점 수 (0 = 아직 안 읽음)
    pub side: usize,
    /// 높이 0..1 (z 줄마다 x 순서)
    pub heights: Vec<f32>,
    /// 레이어 비율 (정점마다 넷, 합 1)
    pub splat: Vec<[f32; 4]>,
    /// 다시 만들 것
    pub dirty: Dirty,
    /// 편집 횟수
    pub edits: u32,
}

impl PartialEq for TerrainData {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// 다시 만들 부분.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Dirty {
    /// 메시·콜라이더
    pub shape: bool,
    /// 구운 기본색
    pub albedo: bool,
}

impl Terrain {
    /// 칸 크기 (m).
    #[must_use]
    pub fn cell(&self) -> Vec2 {
        #[expect(clippy::cast_precision_loss, reason = "정점 수는 작다")]
        let cells = (self.data.side.max(2) - 1) as f32;
        self.size / cells
    }

    /// 로컬 (x, z) 높이 (m, 쌍선형). 밖이면 `None`.
    #[must_use]
    pub fn height_at(&self, x: f32, z: f32) -> Option<f32> {
        let n = self.data.side;
        if n < 2 || x < 0.0 || z < 0.0 || x > self.size.x || z > self.size.y {
            return None;
        }
        let c = self.cell();
        let (fx, fz) = (x / c.x, z / c.y);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "음수는 0으로 잘리고 큰 값은 min이 격자 안으로 자른다"
        )]
        let (ix, iz) = ((fx as usize).min(n - 2), (fz as usize).min(n - 2));
        #[expect(
            clippy::cast_precision_loss,
            reason = "칸 번호는 f32가 정확히 담는 작은 정수"
        )]
        let (tx, tz) = (fx - ix as f32, fz - iz as f32);
        let h = |x: usize, z: usize| self.data.heights[z * n + x];
        let top = h(ix, iz) + (h(ix + 1, iz) - h(ix, iz)) * tx;
        let bottom = h(ix, iz + 1) + (h(ix + 1, iz + 1) - h(ix, iz + 1)) * tx;
        Some((top + (bottom - top) * tz) * self.height)
    }

    /// 붓: 로컬 (x, z) 둘레 `radius` 안 정점마다 `f(높이 0..1, 세기 0..1)`.
    pub fn brush(&mut self, (x, z): (f32, f32), radius: f32, f: impl Fn(f32, f32) -> f32) -> usize {
        let n = self.data.side;
        let c = self.cell();
        let mut touched = 0;
        for iz in 0..n {
            for ix in 0..n {
                #[expect(
                    clippy::cast_precision_loss,
                    reason = "칸 번호는 f32가 정확히 담는 작은 정수"
                )]
                let d = Vec2::new(ix as f32 * c.x - x, iz as f32 * c.y - z).length();
                if d > radius {
                    continue;
                }
                let weight = smooth(1.0 - d / radius.max(1e-4));
                let h = &mut self.data.heights[iz * n + ix];
                *h = f(*h, weight).clamp(0.0, 1.0);
                touched += 1;
            }
        }
        if touched > 0 {
            self.data.dirty.shape = true;
            self.data.edits += 1;
        }
        touched
    }

    /// 칠하기: 둘레 정점의 `layer` 비율을 `strength`만큼 올리고 나머지를 줄인다.
    pub fn paint(&mut self, (x, z): (f32, f32), radius: f32, layer: usize, strength: f32) -> usize {
        let n = self.data.side;
        let c = self.cell();
        let mut touched = 0;
        for iz in 0..n {
            for ix in 0..n {
                #[expect(
                    clippy::cast_precision_loss,
                    reason = "칸 번호는 f32가 정확히 담는 작은 정수"
                )]
                let d = Vec2::new(ix as f32 * c.x - x, iz as f32 * c.y - z).length();
                if d > radius || layer > 3 {
                    continue;
                }
                let w = &mut self.data.splat[iz * n + ix];
                let amount = (smooth(1.0 - d / radius.max(1e-4)) * strength).clamp(0.0, 1.0);
                for (i, v) in w.iter_mut().enumerate() {
                    *v = if i == layer {
                        *v + (1.0 - *v) * amount
                    } else {
                        *v * (1.0 - amount)
                    };
                }
                touched += 1;
            }
        }
        if touched > 0 {
            self.data.dirty.albedo = true;
            self.data.edits += 1;
        }
        touched
    }
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// 지형 청크 표시 (다시 만들 때 지운다).
#[derive(Component, Debug, Clone, Copy)]
pub struct TerrainChunk {
    /// 지형 엔티티
    pub terrain: Entity,
}

/// 지형 높이·스플랫 맵을 읽거나 쓰지 못한 까닭.
#[derive(Debug, thiserror::Error)]
pub enum TerrainError {
    /// 원본 파일을 읽을 수 없다.
    #[error("{0}")]
    Asset(#[from] engine_asset::AssetError),
    /// PNG를 풀 수 없다.
    #[error("{0}")]
    Decode(#[from] png::DecodingError),
    /// PNG로 묶을 수 없다.
    #[error("{0}")]
    Encode(#[from] png::EncodingError),
    /// 풀어 놓을 버퍼 크기를 셀 수 없다.
    #[error("크기")]
    BufferSize,
    /// 한 변이 PNG 크기 범위를 넘는다.
    #[error("{0}")]
    Side(#[from] std::num::TryFromIntError),
    /// 엔티티에 지형이 없다.
    #[error("지형 없음")]
    NoTerrain,
    /// 높이 맵을 아직 읽지 않았다.
    #[error("아직 읽히지 않은 지형")]
    NotLoaded,
    /// 월드에 에셋 서버가 없다.
    #[error("AssetServer 없음")]
    NoAssetServer,
    /// 파일을 쓸 수 없다.
    #[error("{0}")]
    Write(#[from] std::io::Error),
    /// 저장할 경로가 하나도 없다.
    #[error("heightmap·splatmap 경로가 없습니다")]
    NoPaths,
}

/// 높이 맵 PNG → (한 변, 0..1 높이). 16비트 회색은 그대로, 8비트·색은 밝기.
fn decode_heights(bytes: &[u8]) -> Result<(usize, Vec<f32>), TerrainError> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder.read_info()?;
    let bytes_needed = reader
        .output_buffer_size()
        .ok_or(TerrainError::BufferSize)?;
    let mut buf = vec![0; bytes_needed];
    let info = reader.next_frame(&mut buf)?;
    let (w, h) = (info.width as usize, info.height as usize);
    let channels = info.color_type.samples();
    let wide = info.bit_depth == png::BitDepth::Sixteen;
    let sample = |i: usize| -> f32 {
        if wide {
            f32::from(u16::from_be_bytes([buf[i * 2], buf[i * 2 + 1]])) / 65535.0
        } else {
            f32::from(buf[i]) / 255.0
        }
    };
    let side = w.min(h);
    let mut out = Vec::with_capacity(side * side);
    for z in 0..side {
        for x in 0..side {
            out.push(sample((z * w + x) * channels));
        }
    }
    Ok((side, out))
}

/// 16비트 회색 PNG로 (저장용).
pub(crate) fn encode_heights(side: usize, heights: &[f32]) -> Result<Vec<u8>, TerrainError> {
    let mut out = Vec::new();
    {
        let side = u32::try_from(side)?;
        let mut encoder = png::Encoder::new(&mut out, side, side);
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(png::BitDepth::Sixteen);
        let mut writer = encoder.write_header()?;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "0..1 → u16"
        )]
        let data: Vec<u8> = heights
            .iter()
            .flat_map(|h| ((h.clamp(0.0, 1.0) * 65535.0).round() as u16).to_be_bytes())
            .collect();
        writer.write_image_data(&data)?;
    }
    Ok(out)
}

/// RGBA PNG로 (스플랫 저장용).
pub(crate) fn encode_splat(side: usize, splat: &[[f32; 4]]) -> Result<Vec<u8>, TerrainError> {
    let mut out = Vec::new();
    {
        let side = u32::try_from(side)?;
        let mut encoder = png::Encoder::new(&mut out, side, side);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header()?;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "0..1 → u8"
        )]
        let data: Vec<u8> = splat
            .iter()
            .flat_map(|w| w.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8))
            .collect();
        writer.write_image_data(&data)?;
    }
    Ok(out)
}

fn key_of(terrain: Entity, chunk: (usize, usize)) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    ("terrain", terrain.to_bits(), chunk).hash(&mut h);
    h.finish()
}

/// LOD 단계 메시 열쇠.
fn lod_key(key: u64, level: u64) -> u64 {
    key ^ level.wrapping_mul(0xA24B_AED4_963E_E407)
}

fn albedo_id(terrain: Entity) -> AssetId {
    AssetId::from_uid(&format!("terrain#{}#albedo", terrain.to_bits()))
}

/// 처음 볼 때 높이·스플랫을 읽는다. 이미지가 아직이면 `false` (다음 프레임에 다시).
fn load(world: &mut World, entity: Entity) -> bool {
    let Some(t) = world.get::<Terrain>(entity).cloned() else {
        return false;
    };
    let heights = match &t.heightmap {
        Some(reference) => {
            let Some(server) = world.resource_mut::<AssetServer>() else {
                return false;
            };
            let Some(id) = server.resolve(reference) else {
                tracing::warn!(path = %reference.path, "지형 높이 맵을 찾을 수 없음 (평평하게)");
                return finish_load(world, entity, None, &t);
            };
            let read = server.read_bytes(id).map_err(TerrainError::from);
            match read.and_then(|(b, _)| decode_heights(&b)) {
                Ok(h) => Some(h),
                Err(error) => {
                    tracing::warn!(%error, "지형 높이 맵을 읽을 수 없음 (평평하게)");
                    None
                }
            }
        }
        None => None,
    };
    finish_load(world, entity, heights, &t)
}

fn finish_load(
    world: &mut World,
    entity: Entity,
    heights: Option<(usize, Vec<f32>)>,
    t: &Terrain,
) -> bool {
    let (side, heights) = heights.unwrap_or_else(|| {
        let side = t.resolution.clamp(2, 1025) as usize;
        (side, vec![0.0; side * side])
    });
    let splat = splat_weights(world, t, side);
    if let Some(terrain) = world.get_mut::<Terrain>(entity) {
        terrain.data = TerrainData {
            side,
            heights,
            splat,
            dirty: Dirty {
                shape: true,
                albedo: true,
            },
            edits: 0,
        };
    }
    true
}

/// 스플랫 맵을 정점 격자 크기로 (가장 가까운 픽셀).
fn splat_weights(world: &mut World, t: &Terrain, side: usize) -> Vec<[f32; 4]> {
    let first = vec![[1.0, 0.0, 0.0, 0.0]; side * side];
    let Some(reference) = &t.splatmap else {
        return first;
    };
    let Some(server) = world.resource_mut::<AssetServer>() else {
        return first;
    };
    let Some(Ok((w, h, rgba))) = server.resolve(reference).map(|id| {
        server
            .read_bytes(id)
            .and_then(|(b, _)| engine_asset::decode_png(b))
    }) else {
        return first;
    };
    let (w, h) = (w as usize, h as usize);
    (0..side * side)
        .map(|i| {
            let (x, z) = (i % side, i / side);
            let (px, pz) = (
                x * (w - 1) / (side - 1).max(1),
                z * (h - 1) / (side - 1).max(1),
            );
            let p = &rgba[(pz * w + px) * 4..(pz * w + px) * 4 + 4];
            let v = [p[0], p[1], p[2], p[3]].map(|c| f32::from(c) / 255.0);
            let sum: f32 = v.iter().sum();
            if sum <= 1e-4 {
                [1.0, 0.0, 0.0, 0.0]
            } else {
                v.map(|c| c / sum)
            }
        })
        .collect()
}

/// 청크 범위 (정점 번호 x0, z0, x1, z1).
fn chunk_range(t: &Terrain, (cx, cz): (usize, usize)) -> (usize, usize, usize, usize) {
    let n = t.data.side;
    let step = t.chunk.max(1) as usize;
    let (x0, z0) = (cx * step, cz * step);
    (x0, z0, (x0 + step).min(n - 1), (z0 + step).min(n - 1))
}

/// 청크 가운데 (지형 로컬, 높이 0). 청크 엔티티 위치 = LOD 거리 기준.
fn chunk_center(t: &Terrain, chunk: (usize, usize)) -> Vec3 {
    let (x0, z0, x1, z1) = chunk_range(t, chunk);
    let c = t.cell();
    #[expect(clippy::cast_precision_loss, reason = "정점 번호")]
    let center = Vec3::new(
        (x0 + x1) as f32 * 0.5 * c.x,
        0.0,
        (z0 + z1) as f32 * 0.5 * c.y,
    );
    center
}

/// `stride` 정점마다 고른 번호 (끝은 꼭 넣음).
fn picks(from: usize, to: usize, stride: usize) -> Vec<usize> {
    let mut out: Vec<usize> = (from..=to).step_by(stride.max(1)).collect();
    if out.last() != Some(&to) {
        out.push(to);
    }
    out
}

/// 청크 하나의 메시 (청크 가운데 기준, 기본색 UV = 지형 전체 0..1). `stride` 정점마다 (LOD),
/// 가장자리에 아래로 내린 치마를 붙여 이웃 청크와 간격이 달라도 틈이 보이지 않게 한다.
fn chunk_mesh(t: &Terrain, chunk: (usize, usize), stride: usize) -> MeshData {
    let n = t.data.side;
    let (x0, z0, x1, z1) = chunk_range(t, chunk);
    let c = t.cell();
    let origin = chunk_center(t, chunk);
    let h = |x: usize, z: usize| t.data.heights[z * n + x] * t.height;
    let (xs, zs) = (picks(x0, x1, stride), picks(z0, z1, stride));
    let mut mesh = MeshData::default();
    #[expect(
        clippy::cast_precision_loss,
        reason = "칸 번호는 f32가 정확히 담는 작은 정수"
    )]
    let vertex = |mesh: &mut MeshData, x: usize, z: usize, drop: f32| {
        let (xl, xr) = (x.saturating_sub(1), (x + 1).min(n - 1));
        let (zd, zu) = (z.saturating_sub(1), (z + 1).min(n - 1));
        let dx = (h(xr, z) - h(xl, z)) / (c.x * (xr - xl) as f32);
        let dz = (h(x, zu) - h(x, zd)) / (c.y * (zu - zd) as f32);
        let normal = Vec3::new(-dx, 1.0, -dz).normalize();
        mesh.positions.push([
            x as f32 * c.x - origin.x,
            h(x, z) - drop,
            z as f32 * c.y - origin.z,
        ]);
        mesh.normals.push(normal.to_array());
        mesh.uvs
            .push([x as f32 / (n - 1) as f32, z as f32 / (n - 1) as f32]);
    };
    for &z in &zs {
        for &x in &xs {
            vertex(&mut mesh, x, z, 0.0);
        }
    }
    let row = u32::try_from(xs.len()).unwrap_or(0);
    let index = |ix: usize, iz: usize| {
        u32::try_from(iz).unwrap_or(0) * row + u32::try_from(ix).unwrap_or(0)
    };
    for iz in 0..zs.len() - 1 {
        for ix in 0..xs.len() - 1 {
            let i = index(ix, iz);
            mesh.indices
                .extend_from_slice(&[i, i + row, i + 1, i + 1, i + row, i + row + 1]);
        }
    }
    #[expect(clippy::cast_precision_loss, reason = "간격은 작다")]
    let skirt = (c.x.max(c.y) * stride as f32 * 2.0).max(0.5);
    let (lx, lz) = (xs.len() - 1, zs.len() - 1);
    let mut border: Vec<(usize, usize)> = (0..lx).map(|i| (i, 0)).collect();
    border.extend((0..lz).map(|i| (lx, i)));
    border.extend((1..=lx).rev().map(|i| (i, lz)));
    border.extend((1..=lz).rev().map(|i| (0, i)));
    for k in 0..border.len() {
        let (a, b) = (border[k], border[(k + 1) % border.len()]);
        let top_a = index(a.0, a.1);
        let top_b = index(b.0, b.1);
        let low = u32::try_from(mesh.positions.len()).unwrap_or(0);
        vertex(&mut mesh, xs[a.0], zs[a.1], skirt);
        vertex(&mut mesh, xs[b.0], zs[b.1], skirt);
        mesh.indices.extend_from_slice(&[
            top_a,
            low,
            top_b,
            top_b,
            low,
            low + 1,
            top_a,
            top_b,
            low,
            top_b,
            low + 1,
            low,
        ]);
    }
    mesh
}

/// 레이어 텍스처를 스플랫 비율로 섞어 기본색 이미지를 굽는다 (반복 텍스처는 `tiling`만큼).
fn bake_albedo(t: &Terrain, textures: &[Option<Arc<Image>>]) -> Image {
    let size = t.albedo_size.clamp(16, 4096);
    let n = t.data.side;
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    for py in 0..size {
        for px in 0..size {
            #[expect(clippy::cast_precision_loss, reason = "픽셀 좌표")]
            let (u, v) = (
                (px as f32 + 0.5) / size as f32,
                (py as f32 + 0.5) / size as f32,
            );
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                clippy::cast_precision_loss,
                reason = "정점 번호"
            )]
            let (ix, iz) = (
                ((u * (n - 1) as f32).round() as usize).min(n - 1),
                ((v * (n - 1) as f32).round() as usize).min(n - 1),
            );
            let weights = t
                .data
                .splat
                .get(iz * n + ix)
                .copied()
                .unwrap_or([1.0, 0.0, 0.0, 0.0]);
            let mut color = Vec3::ZERO;
            for (i, layer) in t.layers.iter().take(4).enumerate() {
                if weights[i] <= 0.0 {
                    continue;
                }
                let base = Vec3::new(layer.color.r, layer.color.g, layer.color.b);
                let tex = textures
                    .get(i)
                    .and_then(Option::as_ref)
                    .map_or(Vec3::ONE, |img| {
                        let tiling = layer.tiling.max(0.01);
                        let (tu, tv) = (
                            (u * t.size.x / tiling).fract(),
                            (v * t.size.y / tiling).fract(),
                        );
                        #[expect(
                            clippy::cast_possible_truncation,
                            clippy::cast_sign_loss,
                            clippy::cast_precision_loss,
                            reason = "텍셀"
                        )]
                        let (sx, sy) = (
                            ((tu * img.width as f32) as u32).min(img.width - 1),
                            ((tv * img.height as f32) as u32).min(img.height - 1),
                        );
                        let at = ((sy * img.width + sx) * 4) as usize;
                        let p = &img.rgba[at..at + 3];
                        // sRGB 텍스처는 선형으로 섞는다
                        Vec3::new(p[0].into(), p[1].into(), p[2].into()) / 255.0
                    });
                color += base * tex.powf(2.2) * weights[i];
            }
            let out = color.powf(1.0 / 2.2) * 255.0;
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "0..255"
            )]
            rgba.extend_from_slice(&[out.x as u8, out.y as u8, out.z as u8, 255]);
        }
    }
    Image {
        width: size,
        height: size,
        rgba: rgba.into(),
        settings: ImageSettings {
            srgb: true,
            filter: Filter::Linear,
        },
        version: t.data.edits + 1,
    }
}

/// 바뀐 지형의 청크 메시·기본색·콜라이더를 다시 만든다.
fn update_terrains(world: &mut World) {
    let entities: Vec<Entity> = world
        .query::<(Entity, &Terrain)>()
        .map(|(e, _)| e)
        .collect();
    for entity in entities {
        let fresh = world
            .get::<Terrain>(entity)
            .is_some_and(|t| t.data.side == 0);
        if fresh && !load(world, entity) {
            continue;
        }
        let Some(terrain) = world.get::<Terrain>(entity).cloned() else {
            continue;
        };
        if terrain.data.dirty.albedo {
            bake(world, entity, &terrain);
        }
        if terrain.data.dirty.shape {
            rebuild(world, entity, &terrain);
        }
        if let Some(t) = world.get_mut::<Terrain>(entity) {
            t.data.dirty = Dirty::default();
        }
    }
}

fn bake(world: &mut World, entity: Entity, terrain: &Terrain) {
    let textures: Vec<Option<Arc<Image>>> = terrain
        .layers
        .iter()
        .map(|layer| {
            let reference = layer.texture.as_ref()?;
            let server = world.resource_mut::<AssetServer>()?;
            let id = server.resolve(reference)?;
            let (bytes, _) = server.read_bytes(id).ok()?;
            let (width, height, rgba) = engine_asset::decode_png(bytes).ok()?;
            Some(Arc::new(Image {
                width,
                height,
                rgba: rgba.into(),
                settings: ImageSettings::default(),
                version: 1,
            }))
        })
        .collect();
    let image = bake_albedo(terrain, &textures);
    if let Some(images) = world.resource_mut::<Assets<Image>>() {
        images.insert(albedo_id(entity), image);
    }
}

fn rebuild(world: &mut World, entity: Entity, terrain: &Terrain) {
    let n = terrain.data.side;
    let step = terrain.chunk.max(1) as usize;
    let chunks = (n - 1).div_ceil(step);
    let existing: HashMap<u64, Entity> = world
        .query::<(Entity, &TerrainChunk, &Mesh3d)>()
        .filter(|(_, c, _)| c.terrain == entity)
        .filter_map(|(e, _, m)| match m.source {
            MeshSource::Generated { key } => Some((key, e)),
            _ => None,
        })
        .collect();
    let albedo = Some(albedo_id(entity).0);
    for cz in 0..chunks {
        for cx in 0..chunks {
            let key = key_of(entity, (cx, cz));
            let lod_keys = [lod_key(key, 1), lod_key(key, 2)];
            if let Some(meshes) = world.resource_mut::<GeneratedMeshes>() {
                meshes.set(key, chunk_mesh(terrain, (cx, cz), 1), albedo);
                if terrain.lod_distance > 0.0 {
                    meshes.set(lod_keys[0], chunk_mesh(terrain, (cx, cz), 2), albedo);
                    meshes.set(lod_keys[1], chunk_mesh(terrain, (cx, cz), 4), albedo);
                }
            }
            let lod = Lod3d {
                levels: if terrain.lod_distance > 0.0 {
                    vec![
                        LodLevel {
                            distance: terrain.lod_distance,
                            source: MeshSource::Generated { key: lod_keys[0] },
                        },
                        LodLevel {
                            distance: terrain.lod_distance * 2.0,
                            source: MeshSource::Generated { key: lod_keys[1] },
                        },
                    ]
                } else {
                    Vec::new()
                },
                cull: 0.0,
            };
            if let Some(&chunk) = existing.get(&key) {
                world.insert(chunk, lod);
                continue;
            }
            let chunk = world.spawn((
                engine_ecs::Name::new(format!("TerrainChunk{cx}_{cz}")),
                Transform::from_translation(chunk_center(terrain, (cx, cz)).as_dvec3()),
                lod,
                Mesh3d {
                    source: MeshSource::Generated { key },
                },
                Material3d {
                    roughness: terrain.roughness,
                    ..Material3d::default()
                },
                TerrainChunk { terrain: entity },
                Transient,
            ));
            // 방금 만든 엔티티라 순환이 생길 수 없다.
            let _ = world.set_parent(chunk, entity);
        }
    }
    #[cfg(feature = "physics3d")]
    {
        let cells = u32::try_from(n - 1).unwrap_or(1);
        let collider = engine_physics_3d::Collider3d {
            shape: engine_physics_3d::Shape3d::HeightField {
                rows: cells,
                cols: cells,
                heights: terrain
                    .data
                    .heights
                    .iter()
                    .map(|h| h * terrain.height)
                    .collect(),
                size: terrain.size,
            },
            offset: Vec3::new(terrain.size.x * 0.5, 0.0, terrain.size.y * 0.5),
            ..engine_physics_3d::Collider3d::default()
        };
        world.insert(entity, collider);
    }
}

/// 편집한 높이·스플랫을 지형의 `heightmap`·`splatmap` 파일로 쓴다. 반환: 쓴 에셋 경로.
///
/// # Errors
/// 지형·에셋 서버가 없거나, 경로가 없거나, 쓰기에 실패하면.
pub fn save(world: &World, entity: Entity) -> Result<Vec<String>, TerrainError> {
    let t = world
        .get::<Terrain>(entity)
        .ok_or(TerrainError::NoTerrain)?;
    if t.data.side == 0 {
        return Err(TerrainError::NotLoaded);
    }
    let server = world
        .resource::<AssetServer>()
        .ok_or(TerrainError::NoAssetServer)?;
    let mut written = Vec::new();
    if let Some(reference) = &t.heightmap {
        let bytes = encode_heights(t.data.side, &t.data.heights)?;
        engine_platform::fs::write_output_file(&server.path(&reference.path), &bytes)?;
        written.push(reference.path.clone());
    }
    if let Some(reference) = &t.splatmap {
        let bytes = encode_splat(t.data.side, &t.data.splat)?;
        engine_platform::fs::write_output_file(&server.path(&reference.path), &bytes)?;
        written.push(reference.path.clone());
    }
    if written.is_empty() {
        return Err(TerrainError::NoPaths);
    }
    Ok(written)
}

/// 지형 기능: `Terrain` 등록, 청크·기본색·콜라이더 만들기, `terrain.*` 명령.
#[derive(Debug, Clone, Copy, Default)]
pub struct TerrainPlugin;

impl Plugin for TerrainPlugin {
    fn build(&self, app: &mut App) {
        app.register_component::<Terrain>()
            .register_component::<foliage::TerrainFoliage>()
            .register_command::<foliage::TerrainFoliageStatus>()
            .add_systems(Stage::Update, foliage::update_foliage)
            .register_command::<TerrainRaise>()
            .register_command::<TerrainFlatten>()
            .register_command::<TerrainPaint>()
            .register_command::<TerrainHeight>()
            .register_command::<TerrainSave>()
            .add_systems(Stage::Update, update_terrains);
    }
}

#[cfg(test)]
mod tests;
