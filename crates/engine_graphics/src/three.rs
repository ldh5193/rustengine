//! 3D 그리기 데이터: 카메라, 메시, 머티리얼, 광원. 오른손 Y-up, 1 = 1m, 카메라·해는 -Z를 본다.

use engine_asset::AssetRef;
use engine_ecs::Component;
use engine_reflect::Reflect;
use glam::Vec3;

use crate::Color;

/// 3D 카메라 (원근 투영). 여럿이면 `order`가 큰 것.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Camera3d {
    /// 세로 시야각 (도)
    pub fov_degrees: f32,
    /// 가까운 평면 (m)
    pub near: f32,
    /// 노출 EV100. 클수록 어둡게 찍힌다
    pub exposure_ev100: f32,
    /// 우선순위
    pub order: i32,
    /// 가장자리 계단 줄이기 (톤매핑 안 FXAA)
    pub antialias: bool,
    /// 멀티샘플 안티에일리어싱 표본 수 (1 = 끔, 2 이상 = 4×)
    pub msaa: u32,
    /// 시간 안티에일리어싱 (켜면 FXAA 대신, 깊이 프리패스 사용)
    pub taa: bool,
    /// 가림 컬링: 불투명 물체 뒤에 완전히 숨은 물체를 그리지 않는다 (몇 프레임 전 깊이 기준)
    pub occlusion_culling: bool,
}

impl Default for Camera3d {
    fn default() -> Self {
        Self {
            fov_degrees: 60.0,
            near: 0.05,
            exposure_ev100: 9.7,
            order: 0,
            antialias: true,
            msaa: 1,
            taa: false,
            occlusion_culling: false,
        }
    }
}

impl Camera3d {
    /// 노출 EV100 → 곱할 배율 (물리 기반: 1 / (1.2 · 2^EV100)).
    #[must_use]
    pub fn exposure(&self) -> f32 {
        1.0 / (1.2 * self.exposure_ev100.exp2())
    }
}

/// 메시 출처.
#[derive(Reflect, Debug, Clone, PartialEq)]
pub enum MeshSource {
    /// 정육면체 (한 변 `size` m, 가운데가 원점)
    Cube {
        /// 한 변 길이
        size: f32,
    },
    /// 구 (위도·경도 분할)
    Sphere {
        /// 반지름
        radius: f32,
        /// 경도 분할 수 (위도는 절반)
        segments: u32,
    },
    /// 바닥 (XZ 평면, 위가 +Y)
    Plane {
        /// 한 변 길이
        size: f32,
    },
    /// 코드로 만든 메시 (`GeneratedMeshes`의 열쇠, 지형 청크 등)
    Generated {
        /// 열쇠
        key: u64,
    },
    /// glTF 파일 안의 메시 하나
    Gltf {
        /// 파일
        asset: AssetRef,
        /// 메시 번호
        mesh: u32,
        /// 프리미티브 번호
        primitive: u32,
    },
}

impl Default for MeshSource {
    fn default() -> Self {
        Self::Cube { size: 1.0 }
    }
}

/// 3D 메시를 그린다 (`Transform` 위치에). 머티리얼이 없으면 흰색 무광.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct Mesh3d {
    /// 메시 출처
    pub source: MeshSource,
}

impl Mesh3d {
    /// 정육면체.
    #[must_use]
    pub fn cube(size: f32) -> Self {
        Self {
            source: MeshSource::Cube { size },
        }
    }

    /// 구.
    #[must_use]
    pub fn sphere(radius: f32) -> Self {
        Self {
            source: MeshSource::Sphere {
                radius,
                segments: 32,
            },
        }
    }

    /// 바닥.
    #[must_use]
    pub fn plane(size: f32) -> Self {
        Self {
            source: MeshSource::Plane { size },
        }
    }
}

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
        }
    }
}

/// 카메라를 보는 사각형 하나 (3D 파티클 등). 조명 없이 섞어 그린다.
#[derive(Debug, Clone, PartialEq)]
pub struct Billboard3d {
    /// 가운데 (월드)
    pub position: glam::DVec3,
    /// 한 변 (m)
    pub size: f32,
    /// 색 (알파 포함)
    pub color: Color,
    /// 밝기 (cd/m², 색에 곱해 스스로 빛남)
    pub brightness: f32,
    /// 이미지 (비면 흰 사각형)
    pub image: AssetRef,
}

/// 코드로 만든 메시 하나와 (있으면) 구운 기본색 이미지.
#[derive(Debug, Clone)]
pub struct GeneratedMesh {
    /// 정점·인덱스
    pub data: std::sync::Arc<MeshData>,
    /// 바뀔 때마다 늘린다 (GPU 버퍼를 다시 올림)
    pub version: u32,
    /// `Assets<Image>` 안 기본색 이미지 번호 (머티리얼에 텍스처가 없을 때 씀)
    pub albedo: Option<u64>,
}

/// 코드로 만든 메시 (`MeshSource::Generated { key }`가 가리킨다).
#[derive(Debug, Clone, Default)]
pub struct GeneratedMeshes {
    /// 열쇠 → 메시
    pub meshes: std::collections::HashMap<u64, GeneratedMesh>,
}

impl GeneratedMeshes {
    /// 메시를 넣거나 바꾼다 (버전이 오른다).
    pub fn set(&mut self, key: u64, data: MeshData, albedo: Option<u64>) {
        let version = self.meshes.get(&key).map_or(1, |m| m.version + 1);
        self.meshes.insert(
            key,
            GeneratedMesh {
                data: std::sync::Arc::new(data),
                version,
                albedo,
            },
        );
    }
}

/// 물 표면: 엔티티 위치의 수평 사각형(`size`, 로컬 XZ)에 물결·하늘 반사·물가 옅어짐을 그린다.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
#[reflect(default)]
pub struct Water3d {
    /// 크기 (x·z, m)
    pub size: glam::Vec2,
    /// 물색 (알파 = 위에서 내려다볼 때의 불투명도)
    pub color: Color,
    /// 물결 세기 (0 = 잔잔)
    pub wave_strength: f32,
    /// 가장 긴 물결의 파장 (m)
    pub wave_length: f32,
    /// 물결 빠르기 배율
    pub wave_speed: f32,
    /// 물가에서 이 깊이(m)까지 서서히 옅어진다
    pub shore_fade: f32,
}

impl Default for Water3d {
    fn default() -> Self {
        Self {
            size: glam::Vec2::splat(20.0),
            color: Color::rgba(0.05, 0.22, 0.28, 0.75),
            wave_strength: 1.0,
            wave_length: 6.0,
            wave_speed: 1.0,
            shore_fade: 0.6,
        }
    }
}

/// GPU 파티클 이미터: 입자 상태를 GPU에 두고 컴퓨트 셰이더로 움직인다 (수만 개). 로컬 +Y 원뿔로 뿜고, 더하기 섞기로 스스로 빛난다.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
#[reflect(default)]
pub struct GpuParticles3d {
    /// 최대 입자 수 (GPU 버퍼 크기)
    pub capacity: u32,
    /// 초당 뿜는 수
    pub rate: f32,
    /// 수명 범위 (초)
    pub lifetime: glam::Vec2,
    /// 속도 범위 (m/s)
    pub speed: glam::Vec2,
    /// 퍼짐 (원뿔 전체 각, 도)
    pub spread: f32,
    /// 뿜는 자리 흔들림 (m)
    pub radius: f32,
    /// 중력 (m/s², 위로 뜨면 +Y)
    pub gravity: Vec3,
    /// 끌림 (1/초)
    pub drag: f32,
    /// 크기 (시작, 끝, m)
    pub size: glam::Vec2,
    /// 시작 색
    pub start_color: Color,
    /// 끝 색
    pub end_color: Color,
    /// 밝기 (cd/m²)
    pub brightness: f32,
    /// 뿜는 중
    pub playing: bool,
    /// 시드
    pub seed: u32,
}

impl Default for GpuParticles3d {
    fn default() -> Self {
        Self {
            capacity: 20_000,
            rate: 4000.0,
            lifetime: glam::Vec2::new(1.5, 3.0),
            speed: glam::Vec2::new(1.0, 3.0),
            spread: 40.0,
            radius: 0.1,
            gravity: Vec3::new(0.0, -1.0, 0.0),
            drag: 0.2,
            size: glam::Vec2::new(0.06, 0.01),
            start_color: Color::rgba(1.0, 0.8, 0.4, 1.0),
            end_color: Color::rgba(1.0, 0.3, 0.1, 0.0),
            brightness: 3000.0,
            playing: true,
            seed: 1,
        }
    }
}

/// 반사 프로브: 엔티티 위치에서 주변을 큐브맵으로 구워, 상자(`extent` 반 크기) 안 물체의 정반사·확산 환경광을 하늘 대신 그것으로 (4개까지, 카메라에 가까운 순).
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
#[reflect(default)]
pub struct ReflectionProbe3d {
    /// 영향 상자 반 크기 (m, 상자 투영에도 씀)
    pub extent: Vec3,
    /// 밝기 배율
    pub intensity: f32,
    /// 확산 간접광 세기 (0 = 정반사만, 1 = 상자 안 환경광을 프로브가 본 주변 색으로)
    pub diffuse: f32,
    /// 올리면 다시 굽는다
    pub revision: u32,
}

impl Default for ReflectionProbe3d {
    fn default() -> Self {
        Self {
            extent: Vec3::splat(5.0),
            intensity: 1.0,
            diffuse: 0.0,
            revision: 0,
        }
    }
}

/// 데칼: 엔티티의 -Z 쪽으로 상자(`size`, m, 가운데 = 엔티티) 안 불투명 표면에 이미지를 투영한다. 표면처럼 조명을 받는다.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
#[reflect(default)]
pub struct Decal3d {
    /// 이미지 (알파 = 모양, 비면 흰 사각형)
    pub image: Option<AssetRef>,
    /// 색 (이미지에 곱함, 알파 = 진하기)
    pub color: Color,
    /// 상자 크기 (x·y = 이미지 가로·세로, z = 투영 깊이)
    pub size: Vec3,
    /// 거칠기
    pub roughness: f32,
    /// 발광 밝기 (cd/m², 0 = 없음)
    pub brightness: f32,
    /// 겹칠 때 그리는 순서 (클수록 위)
    pub order: i32,
}

impl Default for Decal3d {
    fn default() -> Self {
        Self {
            image: None,
            color: Color::WHITE,
            size: Vec3::ONE,
            roughness: 0.8,
            brightness: 0.0,
            order: 0,
        }
    }
}

/// 조명을 받는 메시 입자 하나 (파편 등).
#[derive(Debug, Clone, PartialEq)]
pub struct MeshParticle3d {
    /// 가운데 (월드)
    pub position: glam::DVec3,
    /// 회전
    pub rotation: glam::Quat,
    /// 크기 배율
    pub size: f32,
    /// 메시
    pub source: MeshSource,
    /// 머티리얼 (기본색에 입자 색을 곱함)
    pub material: Material3d,
}

/// 이번 프레임 그릴 빌보드·메시 입자 (프레임마다 비운다).
#[derive(Debug, Clone, Default)]
pub struct Billboards3d {
    /// 빌보드
    pub items: Vec<Billboard3d>,
    /// 메시 입자
    pub meshes: Vec<MeshParticle3d>,
}

/// 거리별 메시 하나.
#[derive(Reflect, Debug, Clone, PartialEq, Default)]
#[reflect(default)]
pub struct LodLevel {
    /// 카메라가 이 거리(m)보다 멀면 이 메시
    pub distance: f32,
    /// 메시 출처
    pub source: MeshSource,
}

/// 거리별 메시 (LOD). `Mesh3d`와 함께: 가까우면 `Mesh3d`, `levels`의 거리를 넘을 때마다 그 메시, `cull` 너머는 그리지 않는다.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
#[reflect(default)]
pub struct Lod3d {
    /// 먼 순서로 늘어나는 단계
    pub levels: Vec<LodLevel>,
    /// 이보다 멀면 그리지 않음 (m, 0 = 끔)
    pub cull: f32,
}

impl Lod3d {
    /// 카메라 거리 `distance`에서 쓸 메시 (`None` = 그리지 않음).
    #[must_use]
    pub fn pick<'a>(&'a self, base: &'a MeshSource, distance: f32) -> Option<&'a MeshSource> {
        if self.cull > 0.0 && distance > self.cull {
            return None;
        }
        Some(
            self.levels
                .iter()
                .filter(|l| distance > l.distance)
                .max_by(|a, b| a.distance.total_cmp(&b.distance))
                .map_or(base, |l| &l.source),
        )
    }
}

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

/// 해 (평행광). 방향 = `Transform`의 -Z, 세기는 lux.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct DirectionalLight {
    /// 빛 색 (선형)
    pub color: Color,
    /// 조도 (lux)
    pub illuminance: f32,
    /// 그림자를 드리운다 (해 하나만)
    pub shadows: bool,
}

impl Default for DirectionalLight {
    fn default() -> Self {
        Self {
            color: Color::WHITE,
            illuminance: 10_000.0,
            shadows: true,
        }
    }
}

/// 점광원. 세기는 lumen, `range` 밖은 0.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
#[reflect(default)]
pub struct PointLight {
    /// 빛 색 (선형)
    pub color: Color,
    /// 광속 (lumen)
    pub intensity: f32,
    /// 영향 반경 (m)
    pub range: f32,
    /// 그림자 (큐브 6면, 그림자 켠 빛 수에 한도)
    pub shadows: bool,
}

impl Default for PointLight {
    fn default() -> Self {
        Self {
            color: Color::WHITE,
            intensity: 100_000.0,
            range: 20.0,
            shadows: false,
        }
    }
}

/// 스폿 라이트: `Transform`의 -Z 방향 원뿔. 세기는 lumen (같은 광속의 점광원과 원뿔 안 밝기가 같다).
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
#[reflect(default)]
pub struct SpotLight {
    /// 빛 색 (선형)
    pub color: Color,
    /// 광속 (lumen)
    pub intensity: f32,
    /// 영향 반경 (m)
    pub range: f32,
    /// 안쪽 원뿔 반각 (도, 이 안은 최대 밝기)
    pub inner_angle: f32,
    /// 바깥 원뿔 반각 (도, 밖은 0)
    pub outer_angle: f32,
    /// 그림자
    pub shadows: bool,
}

impl Default for SpotLight {
    fn default() -> Self {
        Self {
            color: Color::WHITE,
            intensity: 100_000.0,
            range: 20.0,
            inner_angle: 20.0,
            outer_angle: 30.0,
            shadows: true,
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

/// 사방에서 오는 고른 빛. 여럿이면 처음 것.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct AmbientLight {
    /// 색 (선형)
    pub color: Color,
    /// 밝기 (cd/m²)
    pub brightness: f32,
}

impl Default for AmbientLight {
    fn default() -> Self {
        Self {
            color: Color::WHITE,
            brightness: 300.0,
        }
    }
}

/// 한 메시의 정점·인덱스 (CPU). 삼각형은 반시계가 앞면.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MeshData {
    /// 위치 (m)
    pub positions: Vec<[f32; 3]>,
    /// 법선 (길이 1)
    pub normals: Vec<[f32; 3]>,
    /// 텍스처 좌표
    pub uvs: Vec<[f32; 2]>,
    /// 탄젠트 (xyz, w = 바이탄젠트 부호). 비면 그릴 때 UV로 계산한다
    pub tangents: Vec<[f32; 4]>,
    /// 삼각형 인덱스
    pub indices: Vec<u32>,
    /// 정점마다 관절 번호 넷 (스킨 메시만, 아니면 비어 있음)
    pub joints: Vec<[u16; 4]>,
    /// 정점마다 관절 가중치 넷 (합 1)
    pub weights: Vec<[f32; 4]>,
}

/// 메시 데이터 오류.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MeshError {
    /// 정점 속성 수가 다르다
    #[error("정점 속성 수가 다름: 위치 {positions}, 법선 {normals}, UV {uvs}")]
    Mismatch {
        /// 위치 수
        positions: usize,
        /// 법선 수
        normals: usize,
        /// UV 수
        uvs: usize,
    },
    /// 인덱스가 3의 배수가 아니다
    #[error("인덱스 {0}개는 삼각형으로 나뉘지 않음")]
    NotTriangles(usize),
    /// 인덱스가 정점 수를 넘는다
    #[error("인덱스 {index}가 정점 수 {count}를 넘음")]
    OutOfRange {
        /// 인덱스
        index: u32,
        /// 정점 수
        count: usize,
    },
}

impl MeshData {
    /// 관절 행렬(메시 공간, 관절 순서)로 위치·법선을 옮긴 새 메시 (선형 블렌드 스키닝).
    /// 스킨이 없거나 관절 번호가 범위를 벗어난 정점은 그대로 둔다.
    #[must_use]
    pub fn skinned(&self, matrices: &[glam::Mat4]) -> Self {
        let mut out = Self {
            positions: Vec::with_capacity(self.positions.len()),
            normals: Vec::with_capacity(self.normals.len()),
            uvs: self.uvs.clone(),
            indices: self.indices.clone(),
            ..Self::default()
        };
        let tangents = self.tangents_or_computed();
        for (i, (p, n)) in self.positions.iter().zip(&self.normals).enumerate() {
            let (joints, weights) = (self.joints.get(i), self.weights.get(i));
            let mut m = glam::Mat4::ZERO;
            let mut total = 0.0;
            if let (Some(joints), Some(weights)) = (joints, weights) {
                for (j, w) in joints.iter().zip(weights) {
                    if *w > 0.0
                        && let Some(joint) = matrices.get(usize::from(*j))
                    {
                        m += *joint * *w;
                        total += w;
                    }
                }
            }
            let tangent = tangents.get(i).copied().unwrap_or([1.0, 0.0, 0.0, 1.0]);
            if total <= 1e-6 {
                out.positions.push(*p);
                out.normals.push(*n);
                out.tangents.push(tangent);
                continue;
            }
            let m = m * (1.0 / total);
            let t3 = m
                .transform_vector3(glam::Vec3::new(tangent[0], tangent[1], tangent[2]))
                .normalize_or_zero();
            out.tangents.push([t3.x, t3.y, t3.z, tangent[3]]);
            out.positions
                .push(m.transform_point3(glam::Vec3::from(*p)).to_array());
            out.normals.push(
                m.transform_vector3(glam::Vec3::from(*n))
                    .normalize_or_zero()
                    .to_array(),
            );
        }
        out
    }

    /// 탄젠트 (없으면 삼각형 UV 방향으로 계산, UV도 없으면 법선에 수직인 아무 방향).
    #[must_use]
    pub fn tangents_or_computed(&self) -> Vec<[f32; 4]> {
        let count = self.positions.len();
        if self.tangents.len() == count {
            return self.tangents.clone();
        }
        let mut tan = vec![glam::Vec3::ZERO; count];
        let mut bit = vec![glam::Vec3::ZERO; count];
        for tri in self.indices.as_chunks::<3>().0 {
            let corners = tri.map(|i| i as usize);
            if corners.iter().any(|i| *i >= count) {
                continue;
            }
            let pos = |i: usize| glam::Vec3::from(self.positions[corners[i]]);
            let uv =
                |i: usize| glam::Vec2::from(self.uvs.get(corners[i]).copied().unwrap_or([0.0; 2]));
            let (e1, e2) = (pos(1) - pos(0), pos(2) - pos(0));
            let (d1, d2) = (uv(1) - uv(0), uv(2) - uv(0));
            let det = d1.x * d2.y - d2.x * d1.y;
            if det.abs() < 1e-12 {
                continue;
            }
            let along_u = (e1 * d2.y - e2 * d1.y) / det;
            let along_v = (e2 * d1.x - e1 * d2.x) / det;
            for i in corners {
                tan[i] += along_u;
                bit[i] += along_v;
            }
        }
        (0..count)
            .map(|i| {
                let n = glam::Vec3::from(self.normals.get(i).copied().unwrap_or([0.0, 1.0, 0.0]));
                let t = (tan[i] - n * n.dot(tan[i])).normalize_or_zero();
                let t = if t == glam::Vec3::ZERO {
                    n.any_orthonormal_vector()
                } else {
                    t
                };
                let w = if n.cross(t).dot(bit[i]) < 0.0 {
                    -1.0
                } else {
                    1.0
                };
                [t.x, t.y, t.z, w]
            })
            .collect()
    }

    /// 정점 수.
    #[must_use]
    pub fn vertex_count(&self) -> usize {
        self.positions.len()
    }

    /// 속성 수·인덱스 범위를 확인한다.
    ///
    /// # Errors
    /// 모양이 맞지 않으면 [`MeshError`].
    pub fn validate(&self) -> Result<(), MeshError> {
        let count = self.positions.len();
        if self.normals.len() != count || self.uvs.len() != count {
            return Err(MeshError::Mismatch {
                positions: count,
                normals: self.normals.len(),
                uvs: self.uvs.len(),
            });
        }
        if !self.indices.len().is_multiple_of(3) {
            return Err(MeshError::NotTriangles(self.indices.len()));
        }
        if let Some(&index) = self.indices.iter().find(|i| **i as usize >= count) {
            return Err(MeshError::OutOfRange { index, count });
        }
        Ok(())
    }

    /// 정육면체 (면마다 정점 4개).
    #[must_use]
    pub fn cube(size: f32) -> Self {
        let h = size * 0.5;
        let faces: [([f32; 3], [f32; 3], [f32; 3]); 6] = [
            ([1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]),
            ([-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
            ([0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, -1.0]),
            ([0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
            ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            ([0.0, 0.0, -1.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        ];
        let mut mesh = Self::default();
        for (n, u, v) in faces {
            let base = u32::try_from(mesh.positions.len()).unwrap_or(0);
            for (su, sv) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                mesh.positions
                    .push(std::array::from_fn(|i| (n[i] + u[i] * su + v[i] * sv) * h));
                mesh.normals.push(n);
                mesh.uvs
                    .push([f32::midpoint(su, 1.0), f32::midpoint(1.0, -sv)]);
            }
            mesh.indices
                .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        }
        mesh
    }

    /// 바닥 (XZ 평면, 위 +Y).
    #[must_use]
    pub fn plane(size: f32) -> Self {
        let h = size * 0.5;
        Self {
            positions: vec![[-h, 0.0, h], [h, 0.0, h], [h, 0.0, -h], [-h, 0.0, -h]],
            normals: vec![[0.0, 1.0, 0.0]; 4],
            uvs: vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
            indices: vec![0, 1, 2, 0, 2, 3],
            ..Self::default()
        }
    }

    /// +Z를 보는 사각형 (XY, 한 변 `size`, 가운데가 원점).
    #[must_use]
    pub fn quad(size: f32) -> Self {
        let h = size * 0.5;
        Self {
            positions: vec![[-h, -h, 0.0], [h, -h, 0.0], [h, h, 0.0], [-h, h, 0.0]],
            normals: vec![[0.0, 0.0, 1.0]; 4],
            uvs: vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
            indices: vec![0, 1, 2, 0, 2, 3],
            ..Self::default()
        }
    }

    /// 구. `segments`는 경도 분할 수 (3 이상), 위도는 그 절반.
    #[must_use]
    pub fn sphere(radius: f32, segments: u32) -> Self {
        let lon = segments.max(3);
        let lat = (lon / 2).max(2);
        let mut mesh = Self::default();
        for y in 0..=lat {
            #[expect(clippy::cast_precision_loss, reason = "분할 수는 작다")]
            let v = y as f32 / lat as f32;
            let theta = v * std::f32::consts::PI;
            for x in 0..=lon {
                #[expect(clippy::cast_precision_loss, reason = "분할 수는 작다")]
                let u = x as f32 / lon as f32;
                let phi = u * std::f32::consts::TAU;
                let n = [
                    theta.sin() * phi.cos(),
                    theta.cos(),
                    -theta.sin() * phi.sin(),
                ];
                mesh.positions.push(n.map(|c| c * radius));
                mesh.normals.push(n);
                mesh.uvs.push([u, v]);
            }
        }
        let row = lon + 1;
        for y in 0..lat {
            for x in 0..lon {
                let a = y * row + x;
                let b = a + row;
                mesh.indices
                    .extend_from_slice(&[a, b, a + 1, a + 1, b, b + 1]);
            }
        }
        mesh
    }
}

impl MeshSource {
    /// 기본 도형이면 메시 데이터를 만든다 (glTF는 에셋에서 온다 → `None`).
    #[must_use]
    pub fn primitive(&self) -> Option<MeshData> {
        match self {
            Self::Cube { size } => Some(MeshData::cube(*size)),
            Self::Sphere { radius, segments } => Some(MeshData::sphere(*radius, *segments)),
            Self::Plane { size } => Some(MeshData::plane(*size)),
            Self::Gltf { .. } | Self::Generated { .. } => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(mesh: &MeshData) {
        mesh.validate().unwrap();
        for n in &mesh.normals {
            let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            assert!((len - 1.0).abs() < 1e-4, "법선 길이 {len}");
        }
        for tri in mesh.indices.chunks(3) {
            let [a, b, c] = [0, 1, 2].map(|i| glam::Vec3::from(mesh.positions[tri[i] as usize]));
            let face = (b - a).cross(c - a);
            if face.length() < 1e-6 {
                continue;
            }
            let n = glam::Vec3::from(mesh.normals[tri[0] as usize]);
            assert!(
                face.dot(n) > 0.0,
                "앞면이 바깥을 향해야 함: {tri:?} {a} {b} {c} n={n}"
            );
        }
    }

    #[test]
    fn primitives_are_valid_and_face_outward() {
        let cube = MeshData::cube(2.0);
        check(&cube);
        assert_eq!((cube.vertex_count(), cube.indices.len()), (24, 36));
        assert!(
            cube.positions
                .iter()
                .all(|p| p.iter().all(|c| (c.abs() - 1.0).abs() < f32::EPSILON))
        );
        check(&MeshData::plane(10.0));
        let sphere = MeshData::sphere(0.5, 16);
        check(&sphere);
        assert!(
            sphere
                .positions
                .iter()
                .all(|p| ((p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt() - 0.5).abs() < 1e-5)
        );
    }

    #[test]
    fn validation_catches_broken_meshes() {
        let mut mesh = MeshData::plane(1.0);
        mesh.indices.push(9);
        assert!(matches!(mesh.validate(), Err(MeshError::NotTriangles(7))));
        mesh.indices.extend_from_slice(&[0, 1]);
        assert!(matches!(
            mesh.validate(),
            Err(MeshError::OutOfRange { index: 9, .. })
        ));
        mesh.uvs.pop();
        assert!(matches!(mesh.validate(), Err(MeshError::Mismatch { .. })));
    }

    #[test]
    fn exposure_matches_physical_formula() {
        let camera = Camera3d::default();
        assert!((camera.exposure() - 0.001_002).abs() < 1e-5);
    }
}

#[cfg(test)]
mod skin_tests {
    use super::MeshData;

    #[test]
    fn skinning_blends_joint_matrices_by_weight() {
        let mesh = MeshData {
            positions: vec![[0.0, 1.0, 0.0], [0.0, 2.0, 0.0], [5.0, 0.0, 0.0]],
            normals: vec![[0.0, 0.0, 1.0]; 3],
            uvs: vec![[0.0; 2]; 3],
            indices: vec![0, 1, 2],
            tangents: Vec::new(),
            joints: vec![[0, 0, 0, 0], [0, 1, 0, 0], [9, 0, 0, 0]],
            weights: vec![
                [1.0, 0.0, 0.0, 0.0],
                [0.5, 0.5, 0.0, 0.0],
                [1.0, 0.0, 0.0, 0.0],
            ],
        };
        let lift = glam::Mat4::from_translation(glam::Vec3::Y * 2.0);
        let out = mesh.skinned(&[glam::Mat4::IDENTITY, lift]);
        assert_eq!(out.positions[0], [0.0, 1.0, 0.0], "관절 0 = 제자리");
        assert_eq!(out.positions[1], [0.0, 3.0, 0.0], "반반이면 반만 올라감");
        assert_eq!(out.positions[2], [5.0, 0.0, 0.0], "없는 관절 번호는 그대로");
        assert_eq!(out.indices, mesh.indices);
    }

    #[test]
    fn tangents_follow_the_u_direction_of_the_texture() {
        let plane = MeshData::plane(2.0);
        for t in plane.tangents_or_computed() {
            assert!(
                (t[0] - 1.0).abs() < 1e-5 && t[1].abs() < 1e-5 && t[2].abs() < 1e-5,
                "{t:?}"
            );
            assert!((t[3].abs() - 1.0).abs() < 1e-6);
        }
        let sphere = MeshData::sphere(1.0, 12);
        let normals = &sphere.normals;
        for (t, n) in sphere.tangents_or_computed().iter().zip(normals) {
            let dot = t[0] * n[0] + t[1] * n[1] + t[2] * n[2];
            assert!(dot.abs() < 1e-3, "탄젠트는 법선에 수직");
        }
    }
}
