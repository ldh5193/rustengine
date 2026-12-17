//! 효과: 빌보드, 물, GPU 파티클, 반사 프로브, 데칼, 메시 파티클.

use engine_asset::AssetRef;
use engine_ecs::Component;
use engine_reflect::Reflect;
use glam::Vec3;

use super::material::Material3d;
use super::mesh::MeshSource;
use crate::Color;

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
    /// 굴절 세기 (0 = 끔): 물속이 물결을 따라 일그러져 비쳐 보이고, 깊을수록 물색에 묻힌다
    pub refraction: f32,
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
            refraction: 0.0,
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

/// 라이트 프로브 격자: 엔티티 둘레 상자(`extent` 반 크기, 월드 축 정렬)를 `spacing` 간격 격자로 나눠 점마다 주변색을 굽고, 상자 안 물체의 확산 환경광을 위치별로 보간해 준다 (하나만, 축마다 16점까지).
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
#[reflect(default)]
pub struct LightProbeGrid3d {
    /// 상자 반 크기 (m)
    pub extent: Vec3,
    /// 격자점 간격 (m)
    pub spacing: f32,
    /// 밝기 배율
    pub intensity: f32,
    /// 빛이 튀는 횟수 (굽는 바퀴 수, 1 = 직접광이 한 번 튄 것까지)
    pub bounces: u32,
    /// 올리면 다시 굽는다
    pub revision: u32,
}

impl Default for LightProbeGrid3d {
    fn default() -> Self {
        Self {
            extent: Vec3::new(8.0, 3.0, 8.0),
            spacing: 2.0,
            intensity: 1.0,
            bounces: 2,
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
