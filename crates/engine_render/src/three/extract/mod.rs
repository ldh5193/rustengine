//! 3D Extract: 메시·빛·하늘·후처리·효과를 카메라 기준 f32 렌더 데이터로 옮긴다.

use std::collections::HashMap;
use std::sync::Arc;

use engine_asset::{AssetServer, Assets, Image};
use engine_ecs::World;
use engine_graphics::{GltfModel, MeshData, MeshSource, PostProcess3d};
use engine_transform::{DVec3, Vec3};
use glam::Mat4;

use crate::extract::ExtractedFrame;
use crate::three::ObjectUniform;
use crate::three::extract::mesh::fill_3d;

mod effects;
mod lights;
mod mesh;

/// GPU 메시 캐시 열쇠.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum MeshKey {
    Cube(u32),
    Sphere(u32, u32),
    Plane(u32),
    /// (모델 에셋, 모델 버전, 메시, 프리미티브)
    Gltf(u64, u32, u32, u32),
    /// 카메라를 보는 사각형 (빌보드, 한 변 1)
    Quad,
    /// 코드로 만든 메시 (열쇠, 버전)
    Generated(u64, u32),
    /// 매 프레임 CPU로 휜 스킨 메시 (엔티티 번호)
    Skinned(u64),
}

impl MeshKey {
    fn of(
        source: &MeshSource,
        server: &mut AssetServer,
        models: &Assets<GltfModel>,
    ) -> Option<Self> {
        Some(match source {
            MeshSource::Cube { size } => Self::Cube(size.to_bits()),
            MeshSource::Sphere { radius, segments } => Self::Sphere(radius.to_bits(), *segments),
            MeshSource::Plane { size } => Self::Plane(size.to_bits()),
            MeshSource::Gltf {
                asset,
                mesh,
                primitive,
            } => {
                let id = server.resolve(asset)?;
                Self::Gltf(id.0, models.get(id)?.version, *mesh, *primitive)
            }
            MeshSource::Generated { key } => Self::Generated(*key, 0),
        })
    }

    pub(crate) fn primitive(&self) -> Option<MeshData> {
        Some(match self {
            Self::Cube(size) => MeshData::cube(f32::from_bits(*size)),
            Self::Sphere(radius, segments) => MeshData::sphere(f32::from_bits(*radius), *segments),
            Self::Plane(size) => MeshData::plane(f32::from_bits(*size)),
            Self::Quad => MeshData::quad(1.0),
            Self::Gltf(..) | Self::Skinned(_) | Self::Generated(..) => return None,
        })
    }
}

/// 3D 물체 하나 (카메라 기준 행렬).
#[derive(Debug, Clone)]
pub(crate) struct Object3d {
    pub mesh: MeshKey,
    pub uniform: ObjectUniform,
    /// 기본색·금속성 거칠기·노멀·차폐·발광 이미지 (0 = 없음)
    pub textures: [u64; 5],
    /// 반투명 (뒤에서 앞으로 섞어 그림)
    pub blend: bool,
    /// 양면
    pub double_sided: bool,
    /// 카메라까지 거리 (반투명 정렬)
    pub depth: f32,
    /// 경계 구 (카메라 기준 가운데, 반지름). 반지름 음수 = 컬링 안 함
    pub bounds: [f32; 4],
    /// 이번 프레임에 휜 정점 (`MeshKey::Skinned`일 때)
    pub skinned: Option<Arc<MeshData>>,
    /// 코드로 만든 메시 데이터 (`MeshKey::Generated`일 때, 처음 올릴 때만 씀)
    pub generated: Option<Arc<MeshData>>,
    /// 사용자 표면 셰이더 에셋 번호 (0 = 내장)
    pub shader: u64,
}

/// 점·스폿 빛 하나 (카메라 기준).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Local3d {
    pub pos: Vec3,
    /// 색 × 광도 (cd)
    pub color: Vec3,
    pub range: f32,
    /// 스폿이 비추는 방향
    pub dir: Vec3,
    /// 스폿 (안쪽, 바깥 반각 라디안). 점광원은 `None`
    pub cone: Option<(f32, f32)>,
    pub shadows: bool,
}

/// 하늘 (색은 밝기를 곱한 선형).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Sky3dData {
    pub top: Vec3,
    pub horizon: Vec3,
    pub bottom: Vec3,
    /// 이미지 번호 (0 = 그라데이션)
    pub image: u64,
    pub brightness: f32,
    /// 이미지 밉 수 (렌더러가 채움)
    pub mips: f32,
    pub lighting: f32,
}

/// 거리 안개.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Fog3dData {
    /// 색 × 밝기
    pub color: Vec3,
    pub density: f32,
    pub falloff: f32,
    pub start: f32,
    /// 카메라 월드 높이 (높이 안개)
    pub camera_y: f32,
}

impl std::fmt::Debug for ObjectUniform {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ObjectUniform").finish_non_exhaustive()
    }
}

/// 카메라의 안티에일리어싱·컬링 설정.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct CameraOptions {
    /// FXAA
    pub antialias: bool,
    /// MSAA 표본 수 (1 또는 4)
    pub msaa: u32,
    /// TAA
    pub taa: bool,
    /// 가림 컬링
    pub occlusion: bool,
    /// 그리는 크기의 화면 대비 비율 (0이면 화면 크기)
    pub scale: f32,
    /// 키울 때 또렷하게 하는 세기
    pub sharpen: f32,
}

/// 그리는 크기의 화면 대비 비율 범위.
const SCALE_RANGE: (f32, f32) = (0.25, 1.0);

impl CameraOptions {
    /// 화면 크기 `size`일 때 3D 장면을 그리는 크기.
    pub(crate) fn render_size(&self, (width, height): (u32, u32)) -> (u32, u32) {
        if self.scale <= 0.0 || self.scale >= SCALE_RANGE.1 {
            return (width, height);
        }
        let scale = f64::from(self.scale.max(SCALE_RANGE.0));
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "화면 크기에 1 이하 양수를 곱한 값"
        )]
        let scaled = |v: u32| ((f64::from(v) * scale).round() as u32).max(1);
        (scaled(width), scaled(height))
    }
}

/// 3D 프레임 데이터 (카메라 기준 상대 좌표, f32).
#[derive(Debug, Default)]
pub(crate) struct Frame3d {
    /// 3D 카메라가 있다
    pub active: bool,
    /// 카메라 회전의 역 (카메라가 원점)
    pub view: Mat4,
    pub fov: f32,
    pub near: f32,
    pub exposure: f32,
    /// 카메라의 안티에일리어싱·컬링 설정
    pub options: CameraOptions,
    /// 카메라 월드 위치
    pub eye: DVec3,
    pub objects: Vec<Object3d>,
    /// 이번 프레임에 쓰는 사용자 표면 셰이더
    pub shaders: Vec<crate::shader_source::ShaderData>,
    /// (빛이 오는 쪽, 색 × lux, 그림자)
    pub suns: Vec<(Vec3, Vec3, bool)>,
    /// 점·스폿 빛
    pub locals: Vec<Local3d>,
    pub ambient: Vec3,
    pub sky: Option<Sky3dData>,
    pub fog: Option<Fog3dData>,
    /// 메시별 로컬 경계 구 (프레임을 넘어 유지)
    pub bounds: HashMap<MeshKey, [f32; 4]>,
    /// LOD로 바꾼 물체 수, 거리로 뺀 물체 수
    pub lod: (u32, u32),
    /// 섞은 후처리 (볼륨이 없으면 기본값)
    pub post: PostProcess3d,
    /// 자동 노출 이번 프레임 섞기 비율 (1 - e^(-dt × 빠르기))
    pub adapt: f32,
    /// 3D 디버그 선 (카메라 기준 시작, 끝, 색)
    pub lines: Vec<(Vec3, Vec3, [f32; 4])>,
    /// 데칼 (그리는 순서대로)
    pub decals: Vec<Decal3dData>,
    /// 반사 프로브 (카메라에 가까운 순, 4개까지)
    pub probes: Vec<Probe3dData>,
    /// GPU 파티클 이미터
    pub gpu_emitters: Vec<GpuEmitterData>,
    /// 이번 프레임 시간 (초)
    pub dt: f32,
    /// 지난 시간 (초, 물결)
    pub time: f32,
    /// 물 표면
    pub waters: Vec<Water3dData>,
    /// 체적 안개 (꺼져 있으면 `None`)
    pub volumetric: Option<Volumetric3dData>,
    /// 라이트 프로브 격자
    pub grid: Option<Grid3dData>,
}

/// 라이트 프로브 격자: 카메라 기준 가운데, 상자 반 크기, 축마다 격자점 수, 밝기, 굽는 바퀴 수, 다시 구울지 가리는 열쇠.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Grid3dData {
    pub center: Vec3,
    pub extent: Vec3,
    pub counts: [u32; 3],
    pub intensity: f32,
    pub bounces: u32,
    pub key: u64,
}

/// 물 하나: 단위 사각형(XZ ±0.5) → 카메라 기준 월드 행렬, 색, (물결 세기, 파장, 빠르기, 물가 깊이), 굴절 세기.
#[derive(Debug, Clone)]
pub(crate) struct Water3dData {
    pub model: Mat4,
    pub color: [f32; 4],
    pub waves: [f32; 4],
    pub refraction: f32,
}

/// 체적 안개 설정.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Volumetric3dData {
    pub strength: f32,
    pub range: f32,
    pub anisotropy: f32,
}

/// GPU 파티클 이미터 하나 (엔티티 열쇠, 월드 위치, 뿜는 축 등).
#[derive(Debug, Clone)]
pub(crate) struct GpuEmitterData {
    pub key: u64,
    pub world: DVec3,
    pub axis: Vec3,
    pub spread_cos: f32,
    pub gravity: Vec3,
    pub drag: f32,
    pub lifetime: [f32; 2],
    pub speed: [f32; 2],
    pub size: [f32; 2],
    pub brightness: f32,
    pub radius: f32,
    pub start_color: [f32; 4],
    pub end_color: [f32; 4],
    pub rate: f32,
    pub capacity: u32,
    pub seed: u32,
    pub playing: bool,
}

/// 반사 프로브 하나 (카메라 기준 위치, 상자 반 크기, 밝기, 다시 구울지 가리는 열쇠).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Probe3dData {
    pub position: Vec3,
    pub extent: Vec3,
    pub intensity: f32,
    /// 확산 간접광 세기 (0..1)
    pub diffuse: f32,
    pub key: u64,
}

/// 데칼 하나: 단위 상자(±0.5) → 카메라 기준 월드 행렬, 색, 이미지 번호, (거칠기, 발광).
#[derive(Debug, Clone)]
pub(crate) struct Decal3dData {
    pub model: Mat4,
    pub color: [f32; 4],
    pub image: u64,
    pub params: [f32; 2],
}

pub(crate) fn extract_3d(world: &mut World) {
    let Some(mut frame) = world.remove_resource::<ExtractedFrame>() else {
        return;
    };
    let server = world.remove_resource::<AssetServer>();
    let images = world.remove_resource::<Assets<Image>>();
    let models = world
        .remove_resource::<Assets<GltfModel>>()
        .unwrap_or_default();
    if let (Some(mut server), Some(mut images)) = (server, images) {
        fill_3d(world, &mut frame.three, &mut server, &mut images, &models);
        world.insert_resource(server);
        world.insert_resource(images);
    } else {
        frame.three.active = false;
    }
    world.insert_resource(models);
    world.insert_resource(frame);
}

#[cfg(test)]
mod tests {
    use engine_asset::{AssetServer, Assets, Image, LoadMode};
    use engine_ecs::World;
    use engine_graphics::{Camera3d, Mesh3d};
    use engine_transform::{GlobalTransform, Transform};

    use super::extract_3d;
    use crate::extract::ExtractedFrame;

    #[test]
    fn far_from_origin_is_as_precise_as_near() {
        let relative_at = |base: f64| {
            let mut world = World::new();
            world.insert_resource(AssetServer::new(
                std::env::temp_dir(),
                LoadMode::Sync,
                false,
            ));
            world.insert_resource(Assets::<Image>::default());
            world.insert_resource(ExtractedFrame::default());
            let eye = Transform::from_xyz(base + 0.123_456, 1.5, 4.25);
            let cube = Transform::from_xyz(base + 0.623_456, 0.75, 1.0);
            world.spawn((Camera3d::default(), GlobalTransform::from(eye)));
            world.spawn((Mesh3d::cube(1.0), GlobalTransform::from(cube)));
            extract_3d(&mut world);
            let frame = world.resource::<ExtractedFrame>().unwrap();
            frame.three.objects[0].uniform.model[3]
        };
        let near = relative_at(0.0);
        let far = relative_at(1.0e7);
        assert_eq!(near, [0.5, -0.75, -3.25, 1.0]);
        assert_eq!(far, near, "1e7 m 밖에서도 같은 상대 위치");
    }

    #[test]
    fn render_size_scales_only_between_a_quarter_and_full() {
        let at = |scale| {
            super::CameraOptions {
                scale,
                ..Default::default()
            }
            .render_size((960, 540))
        };
        assert_eq!(at(0.5), (480, 270));
        assert_eq!(at(0.1), (240, 135));
        assert_eq!(at(0.0), (960, 540));
        assert_eq!(at(2.0), (960, 540));
    }
}
