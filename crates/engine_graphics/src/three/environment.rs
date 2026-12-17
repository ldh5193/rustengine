//! 환경: 하늘, 안개, 후처리.

use engine_asset::AssetRef;
use engine_ecs::Component;
use engine_reflect::Reflect;
use glam::Vec3;

use crate::Color;

/// 3D 후처리 볼륨. `extent`가 0이면 전역, 아니면 엔티티 둘레 상자 안에서 (가장자리 `blend_distance`만큼 섞으며) 적용.
/// 여럿이면 `priority` 낮은 것부터 차례로 덮는다.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
#[reflect(default)]
pub struct PostProcess3d {
    /// 적용 순서 (높을수록 나중에, 위에)
    pub priority: i32,
    /// 상자 반 크기 (m, 0 = 전역)
    pub extent: Vec3,
    /// 상자 가장자리에서 섞이는 거리 (m)
    pub blend_distance: f32,
    /// 블룸 세기 (0 = 끔)
    pub bloom_intensity: f32,
    /// 블룸이 생기는 밝기 문턱
    pub bloom_threshold: f32,
    /// 노출 보정 (EV, +1 = 두 배 밝게)
    pub exposure_compensation: f32,
    /// 자동 노출 (화면 평균 밝기를 18% 회색으로)
    pub auto_exposure: bool,
    /// 자동 노출이 따라가는 빠르기 (1/초)
    pub adapt_speed: f32,
    /// 자동 노출 범위 (EV, 최소·최대)
    pub auto_range: [f32; 2],
    /// 대비 (1 = 그대로)
    pub contrast: f32,
    /// 채도 (1 = 그대로, 0 = 흑백)
    pub saturation: f32,
    /// 색온도 (-1 차갑게 .. 1 따뜻하게)
    pub temperature: f32,
    /// 비네트 (화면 가장자리 어둡게, 0..1)
    pub vignette: f32,
    /// 화면 공간 주변광 차폐 세기 (SSAO, 0 = 끔, 1 = 보통)
    pub ambient_occlusion: f32,
    /// 차폐를 찾는 반지름 (m)
    pub ao_radius: f32,
    /// 차폐를 직접광(해·점·스폿)에도 곱하는 비율 (0 = 환경광만)
    pub ao_direct: f32,
    /// 화면 공간 반사 세기 (SSR, 0 = 끔, 1 = 보통): 매끈한 표면·물에 화면 안의 주변이 비친다
    pub screen_reflections: f32,
}

impl Default for PostProcess3d {
    fn default() -> Self {
        Self {
            priority: 0,
            extent: Vec3::ZERO,
            blend_distance: 1.0,
            bloom_intensity: 0.0,
            bloom_threshold: 1.0,
            exposure_compensation: 0.0,
            auto_exposure: false,
            adapt_speed: 1.5,
            auto_range: [-3.0, 3.0],
            contrast: 1.0,
            saturation: 1.0,
            temperature: 0.0,
            vignette: 0.0,
            ambient_occlusion: 0.0,
            ao_radius: 0.6,
            ao_direct: 0.25,
            screen_reflections: 0.0,
        }
    }
}

/// 하늘: 카메라 뒤 배경과 환경광(IBL). 이미지가 있으면 equirect(위도·경도) 이미지, 없으면 세 색 그라데이션.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
#[reflect(default)]
pub struct Sky3d {
    /// 천정 색 (선형)
    pub top: Color,
    /// 지평선 색
    pub horizon: Color,
    /// 땅 쪽 색
    pub bottom: Color,
    /// equirect 하늘 이미지 (sRGB)
    pub image: Option<AssetRef>,
    /// 밝기 (cd/m², 색·이미지에 곱함)
    pub brightness: f32,
    /// 하늘이 물체를 비추는 정도 (0 = 배경만)
    pub lighting: f32,
}

impl Default for Sky3d {
    fn default() -> Self {
        Self {
            top: Color::rgba(0.25, 0.45, 0.85, 1.0),
            horizon: Color::rgba(0.75, 0.82, 0.92, 1.0),
            bottom: Color::rgba(0.3, 0.28, 0.25, 1.0),
            image: None,
            brightness: 2000.0,
            lighting: 1.0,
        }
    }
}

/// 거리 안개: 멀수록 `color`로 (지수). `height_falloff` > 0이면 높이 올라갈수록 옅어진다.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
#[reflect(default)]
pub struct Fog3d {
    /// 안개 색 (선형)
    pub color: Color,
    /// 밝기 (cd/m²)
    pub brightness: f32,
    /// 밀도 (1/m)
    pub density: f32,
    /// 높이에 따른 옅어짐 (1/m, 0 = 끔)
    pub height_falloff: f32,
    /// 이 거리까지는 안개 없음 (m)
    pub start: f32,
    /// 체적 안개 세기 (0 = 끔): 해 그림자 밖 공기가 빛나 빛줄기가 보인다
    pub volumetric: f32,
    /// 체적 안개를 계산하는 거리 (m)
    pub volumetric_range: f32,
    /// 해 쪽을 볼 때 더 밝아지는 정도 (0 = 고르게, 1에 가까울수록 해 쪽으로)
    pub volumetric_anisotropy: f32,
}

impl Default for Fog3d {
    fn default() -> Self {
        Self {
            color: Color::rgba(0.7, 0.75, 0.82, 1.0),
            brightness: 1500.0,
            density: 0.02,
            height_falloff: 0.0,
            start: 0.0,
            volumetric: 0.0,
            volumetric_range: 60.0,
            volumetric_anisotropy: 0.6,
        }
    }
}
