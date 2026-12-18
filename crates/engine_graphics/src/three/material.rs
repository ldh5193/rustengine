//! PBR 머티리얼.

use engine_asset::AssetRef;
use engine_ecs::Component;
use engine_reflect::Reflect;

use crate::Color;

/// 투명도 처리.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AlphaMode3d {
    /// 불투명 (알파 무시)
    #[default]
    Opaque,
    /// 알파가 `alpha_cutoff`보다 작으면 버림 (잎·철망)
    Mask,
    /// 반투명: 뒤에서 앞으로 섞어 그림, 깊이는 쓰지 않음 (유리·연기)
    Blend,
}

/// PBR 머티리얼 (glTF metallic-roughness).
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
#[reflect(default)]
pub struct Material3d {
    /// 기본색 (선형). 텍스처가 있으면 곱한다
    pub base_color: Color,
    /// 기본색 텍스처 (sRGB)
    pub base_color_texture: Option<AssetRef>,
    /// 금속성 0(비금속)..1(금속)
    pub metallic: f32,
    /// 거칠기 0(거울)..1(무광)
    pub roughness: f32,
    /// 금속성(B)·거칠기(G) 텍스처 (선형). 값에 곱한다
    pub metallic_roughness_texture: Option<AssetRef>,
    /// 스스로 내는 빛 (선형 색, cd/m²)
    pub emissive: Color,
    /// 스스로 내는 빛의 세기
    pub emissive_strength: f32,
    /// 조명 없이 기본색 그대로
    pub unlit: bool,
    /// 노멀 맵 (탄젠트 공간, 선형)
    pub normal_texture: Option<AssetRef>,
    /// 노멀 맵 세기
    pub normal_scale: f32,
    /// 앰비언트 차폐 텍스처 (R, 선형). 하늘빛에 곱한다
    pub occlusion_texture: Option<AssetRef>,
    /// 차폐 세기 (0 = 끔)
    pub occlusion_strength: f32,
    /// 발광 텍스처 (sRGB). `emissive`에 곱한다
    pub emissive_texture: Option<AssetRef>,
    /// 투명도 처리
    pub alpha_mode: AlphaMode3d,
    /// `Mask`에서 버리는 기준 알파
    pub alpha_cutoff: f32,
    /// 뒷면도 그린다 (법선을 뒤집어 비춤)
    pub double_sided: bool,
}

impl Default for Material3d {
    fn default() -> Self {
        Self {
            base_color: Color::WHITE,
            base_color_texture: None,
            metallic: 0.0,
            roughness: 0.5,
            metallic_roughness_texture: None,
            emissive: Color::rgba(0.0, 0.0, 0.0, 1.0),
            emissive_strength: 0.0,
            unlit: false,
            normal_texture: None,
            normal_scale: 1.0,
            occlusion_texture: None,
            occlusion_strength: 1.0,
            emissive_texture: None,
            alpha_mode: AlphaMode3d::Opaque,
            alpha_cutoff: 0.5,
            double_sided: false,
        }
    }
}

impl Material3d {
    /// 색만 정한 무광 머티리얼.
    #[must_use]
    pub fn color(base_color: Color) -> Self {
        Self {
            base_color,
            ..Self::default()
        }
    }
}

/// 사용자 표면 셰이더: WGSL 파일의 `fn surface(s: Surface, in: SurfaceInput) -> Surface`로 표면 값을, `fn vertex(position: vec3<f32>, in: VertexInput) -> vec3<f32>`로 정점 위치를 바꾼다 (둘 중 하나만 써도 된다). `Mesh3d`와 같은 엔티티에 붙인다.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct SurfaceShader3d {
    /// 셰이더 (`*.wgsl`)
    pub shader: AssetRef,
    /// 셰이더에 넘길 값 8개 (`in.params0`, `in.params1`)
    pub params: Vec<f32>,
}
