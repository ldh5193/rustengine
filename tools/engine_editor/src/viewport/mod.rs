//! 뷰포트: 에디터 카메라, 화면 ↔ 월드 변환(egui 포인트 기준), 클릭 선택, 기즈모.

mod gizmo;
mod helpers;
mod paint;
mod pick;
mod projection;

use engine_ecs::{Entity, World};
use engine_graphics::{Camera2d, Camera3d};
use engine_scene::Transient;
use engine_transform::Transform;
use glam::{DVec2, DVec3, Quat, Vec3};

pub use self::gizmo::{
    GizmoDrag, Handle, axis_color, drag_transform, follow, gizmo_axes, handle_points, hit_handle,
    nudge, paint_gizmo, ring, transforms_of,
};
pub use self::helpers::{Helper, HelperMode, collect_helpers, helpers_of, paint_helpers};
pub use self::paint::{paint_markers, paint_selection};
pub use self::pick::{pick, surface};
pub use self::projection::Projection;

/// 보는 방식.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    /// 위에서 본 직교 2D.
    TwoD,
    /// 원근 3D 궤도 카메라.
    ThreeD,
}

/// 기즈모 스냅 간격과 격자 표시.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Snap {
    /// 늘 스냅 (꺼져 있으면 Ctrl을 누를 때만).
    pub always: bool,
    /// 뷰포트 격자를 그린다.
    pub grid: bool,
    /// 2D 이동 간격 (월드 단위).
    pub move_2d: f64,
    /// 3D 이동 간격 (m).
    pub move_3d: f64,
    /// 회전 간격 (도).
    pub angle: f64,
    /// 크기 간격.
    pub scale: f32,
}

impl Default for Snap {
    fn default() -> Self {
        Self {
            always: false,
            grid: true,
            move_2d: 8.0,
            move_3d: 0.25,
            angle: 15.0,
            scale: 0.1,
        }
    }
}

/// 기즈모 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GizmoMode {
    /// 이동 (W).
    Move,
    /// 회전 (E).
    Rotate,
    /// 크기 (R).
    Scale,
}

/// 기즈모 기준 축.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GizmoSpace {
    /// 월드 축.
    #[default]
    World,
    /// 엔티티가 돌아간 방향의 축.
    Local,
}

impl GizmoSpace {
    /// 이름으로 고른다 (`world`·`local`).
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "world" => Some(Self::World),
            "local" => Some(Self::Local),
            _ => None,
        }
    }

    /// 명령 결과에 쓰는 이름.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::World => "world",
            Self::Local => "local",
        }
    }
}

/// 에디터 카메라 상태 (씬 카메라와 별개, 문서에 저장되지 않음).
#[derive(Debug, Clone)]
pub struct EditorCamera {
    /// 보기 방식 (2D 또는 3D).
    pub mode: ViewMode,
    /// 2D 화면 가운데 월드 좌표.
    pub center: DVec2,
    /// 2D 확대 배율.
    pub zoom: f32,
    /// 3D 궤도 중심.
    pub target: DVec3,
    /// 3D 수평 각 (라디안).
    pub yaw: f32,
    /// 3D 위아래 각 (라디안).
    pub pitch: f32,
    /// 3D 거리 (m).
    pub distance: f32,
    /// 3D 시야각 (도).
    pub fov_degrees: f32,
    /// 3D 노출 (씬 카메라에서 가져옴).
    pub exposure_ev100: f32,
    /// 만든 카메라 엔티티.
    pub entity: Option<Entity>,
}

impl Default for EditorCamera {
    fn default() -> Self {
        Self {
            mode: ViewMode::TwoD,
            center: DVec2::ZERO,
            zoom: 1.0,
            target: DVec3::ZERO,
            yaw: 0.6,
            pitch: -0.45,
            distance: 12.0,
            fov_degrees: 60.0,
            exposure_ev100: 9.7,
            entity: None,
        }
    }
}

impl EditorCamera {
    /// 3D 카메라 회전.
    #[must_use]
    pub fn rotation(&self) -> Quat {
        Quat::from_euler(glam::EulerRot::YXZ, self.yaw, self.pitch, 0.0)
    }

    /// 3D 카메라 위치.
    #[must_use]
    pub fn eye(&self) -> DVec3 {
        self.target - (self.rotation() * Vec3::NEG_Z).as_dvec3() * f64::from(self.distance)
    }
}

/// 카메라 엔티티를 모드에 맞게 만들고 위치를 맞춘다 (`Update`, 독점 시스템).
pub fn drive_camera(world: &mut World) {
    let Some(camera) = world.resource::<EditorCamera>().cloned() else {
        return;
    };
    let wanted_3d = camera.mode == ViewMode::ThreeD;
    let mut entity = camera.entity.filter(|e| world.contains(*e));
    if let Some(e) = entity
        && (world.has::<Camera3d>(e) != wanted_3d)
    {
        world.despawn(e);
        entity = None;
    }
    let e = entity.unwrap_or_else(|| {
        if wanted_3d {
            world.spawn((
                Camera3d {
                    order: i32::MAX,
                    ..Camera3d::default()
                },
                Transform::default(),
                Transient,
            ))
        } else {
            world.spawn((
                Camera2d {
                    order: i32::MAX,
                    ..Camera2d::default()
                },
                Transform::default(),
                Transient,
            ))
        }
    });
    let transform = if wanted_3d {
        Transform {
            translation: camera.eye(),
            rotation: camera.rotation(),
            scale: Vec3::ONE,
        }
    } else {
        Transform::from_xyz(camera.center.x, camera.center.y, 0.0)
    };
    if let Some(t) = world.get_mut::<Transform>(e) {
        *t = transform;
    }
    if let Some(c) = world.get_mut::<Camera2d>(e) {
        c.zoom = camera.zoom;
    }
    if let Some(c) = world.get_mut::<Camera3d>(e) {
        c.fov_degrees = camera.fov_degrees;
        c.exposure_ev100 = camera.exposure_ev100;
    }
    if let Some(state) = world.resource_mut::<EditorCamera>() {
        state.entity = Some(e);
    }
}
