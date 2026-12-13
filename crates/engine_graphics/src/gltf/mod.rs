//! glTF 2.0 읽기: `.gltf`/`.glb` → 메시·머티리얼·이미지·노드 계층, [`GltfScene`] 펼치기.

use engine_transform::{Quat, Vec3};

use crate::MeshData;

mod parse;
mod scene;
#[cfg(test)]
mod tests;

pub use parse::parse_gltf;

/// glTF를 읽지 못한 까닭.
#[derive(Debug, thiserror::Error)]
pub enum GltfError {
    /// 원본 에셋을 읽을 수 없다.
    #[error("{0}")]
    Asset(#[from] engine_asset::AssetError),
    /// glTF 형식이 아니다.
    #[error("{0}")]
    Format(#[from] gltf::Error),
    /// base64에 쓸 수 없는 글자.
    #[error("base64에 쓸 수 없는 글자 {0}")]
    Base64(char),
    /// base64가 아닌 data URI.
    #[error("base64가 아닌 data URI")]
    DataUri,
    /// 외부 파일을 읽을 수 없다.
    #[error("{}: {source}", path.display())]
    Read {
        /// 읽으려던 파일.
        path: std::path::PathBuf,
        /// 운영체제가 알려 준 원인.
        source: std::io::Error,
    },
    /// GLB에 바이너리 덩어리가 없다.
    #[error("GLB 바이너리 덩어리가 없음")]
    NoBlob,
    /// 메시에 위치 속성이 없다.
    #[error("메시 {0}: 위치가 없음")]
    NoPositions(usize),
    /// 메시 데이터가 맞지 않는다.
    #[error("메시 {mesh}: {source}")]
    Mesh {
        /// 메시 번호.
        mesh: usize,
        /// 원인.
        source: crate::MeshError,
    },
    /// 씬이 하나도 없다.
    #[error("씬이 없음")]
    NoScene,
    /// 이미지가 버퍼 범위를 벗어난다.
    #[error("이미지 버퍼 범위 밖")]
    ImageRange,
}
pub(crate) use scene::expand_gltf_scenes;
pub use scene::{GltfNodes, GltfPart, GltfScene, SkinnedMesh};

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
