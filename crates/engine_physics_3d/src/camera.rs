//! 3인칭 카메라: 대상 둘레를 마우스·오른쪽 스틱으로 돌고, 벽에 막히면 당겨 온다 (UE Spring Arm, Unity Cinemachine Orbital Follow).

use engine_ecs::{Component, Entity, Name, World};
use engine_input::{GamepadAxis, Gamepads, Mouse, MouseButton, MouseButtons};
use engine_reflect::Reflect;
use engine_time::Time;
use engine_transform::{GlobalTransform, Transform};
use glam::{DVec3, Quat, Vec3};

use crate::PhysicsWorld3d;

/// 이 카메라 엔티티(부모 없음)가 `target`을 따라간다.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
#[reflect(default)]
pub struct CameraFollow3d {
    /// 따라갈 엔티티 (이름·씬 키)
    pub target: String,
    /// 대상에서 떨어진 거리 (m)
    pub distance: f32,
    /// 벽에 막혀도 이보다 가까이 오지 않는다 (m)
    pub min_distance: f32,
    /// 대상 원점 위 바라볼 높이 (m)
    pub height: f32,
    /// 좌우 각도 (도, 0 = 대상 뒤쪽 +Z에서 -Z를 봄)
    pub yaw: f32,
    /// 위아래 각도 (도, 음수 = 내려다봄)
    pub pitch: f32,
    /// 위아래 각도 범위 (도)
    pub pitch_limits: [f32; 2],
    /// 마우스 감도 (픽셀당 도)
    pub mouse_sensitivity: f32,
    /// 오른쪽 스틱 속도 (초당 도)
    pub stick_speed: f32,
    /// 마우스를 움직이기만 해도 돈다 (아니면 오른쪽 버튼을 누른 채)
    pub mouse_look: bool,
    /// 따라가는 부드러움 (초, 0 = 바로)
    pub smoothing: f32,
    /// 벽에 막히면 당겨 온다
    pub collide: bool,
    /// 실행 중 상태 (저장하지 않음)
    #[reflect(skip)]
    pub cache: CameraFollow3dCache,
}

impl Default for CameraFollow3d {
    fn default() -> Self {
        Self {
            target: String::new(),
            distance: 5.0,
            min_distance: 0.6,
            height: 1.5,
            yaw: 0.0,
            pitch: -20.0,
            pitch_limits: [-70.0, 45.0],
            mouse_sensitivity: 0.15,
            stick_speed: 140.0,
            mouse_look: false,
            smoothing: 0.08,
            collide: true,
            cache: CameraFollow3dCache::default(),
        }
    }
}

/// `CameraFollow3d`의 실행 중 상태.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CameraFollow3dCache {
    /// 부드럽게 따라가는 바라보는 점
    pub pivot: Option<DVec3>,
    /// 이번 프레임 실제 거리 (벽에 막히면 `distance`보다 짧음)
    pub actual: f32,
    /// 벽에 막혔다
    pub blocked: bool,
}

impl CameraFollow3d {
    /// 카메라 방향.
    #[must_use]
    pub fn rotation(&self) -> Quat {
        Quat::from_rotation_y(self.yaw.to_radians())
            * Quat::from_rotation_x(self.pitch.to_radians())
    }

    /// 땅 위 이동 기준: (앞, 오른쪽) — 입력 "위" = 카메라가 보는 쪽.
    #[must_use]
    pub fn move_basis(&self) -> (Vec3, Vec3) {
        let yaw = Quat::from_rotation_y(self.yaw.to_radians());
        (yaw * Vec3::NEG_Z, yaw * Vec3::X)
    }
}

fn find(world: &mut World, name: &str) -> Option<Entity> {
    world
        .query::<(Entity, &Name)>()
        .find(|(_, n)| n.as_str() == name)
        .map(|(e, _)| e)
}

/// 카메라를 돌리고 옮긴다 (`Update`, 대상의 지난 위치 기준).
pub(crate) fn follow_cameras(world: &mut World) {
    let dt = world.resource::<Time>().map_or(0.0, Time::delta_secs);
    let mouse = world
        .resource::<Mouse>()
        .map_or(glam::Vec2::ZERO, |m| m.delta);
    let held = world
        .resource::<MouseButtons>()
        .is_some_and(|b| b.pressed(MouseButton::Right));
    let stick = world.resource::<Gamepads>().map_or(glam::Vec2::ZERO, |p| {
        glam::Vec2::new(
            p.axis(GamepadAxis::RightStickX),
            p.axis(GamepadAxis::RightStickY),
        )
    });
    let cameras: Vec<(Entity, CameraFollow3d)> = world
        .query::<(Entity, &CameraFollow3d)>()
        .map(|(e, c)| (e, c.clone()))
        .collect();
    for (camera, mut follow) in cameras {
        let Some(target) = find(world, &follow.target) else {
            continue;
        };
        let Some(at) = target_position(world, target) else {
            continue;
        };
        if follow.mouse_look || held {
            follow.yaw -= mouse.x * follow.mouse_sensitivity;
            follow.pitch -= mouse.y * follow.mouse_sensitivity;
        }
        let stick = if stick.length() > 0.15 {
            stick
        } else {
            glam::Vec2::ZERO
        };
        follow.yaw -= stick.x * follow.stick_speed * dt;
        follow.pitch += stick.y * follow.stick_speed * dt;
        follow.pitch = follow
            .pitch
            .clamp(follow.pitch_limits[0], follow.pitch_limits[1]);
        let wanted = at + DVec3::Y * f64::from(follow.height);
        let pivot = match follow.cache.pivot {
            Some(p) if follow.smoothing > 0.0 => {
                let k = 1.0 - (-dt / follow.smoothing).exp();
                p.lerp(wanted, f64::from(k))
            }
            _ => wanted,
        };
        let rotation = follow.rotation();
        let back = rotation * Vec3::Z;
        let mut distance = follow.distance;
        let mut blocked = false;
        if follow.collide
            && let Some(physics) = world.resource::<PhysicsWorld3d>()
            && let Some(hit) = physics.raycast_except(pivot, back, follow.distance, target)
        {
            distance = (hit.distance - 0.2).max(follow.min_distance);
            blocked = true;
        }
        follow.cache = CameraFollow3dCache {
            pivot: Some(pivot),
            actual: distance,
            blocked,
        };
        if let Some(t) = world.get_mut::<Transform>(camera) {
            t.translation = pivot + (back * distance).as_dvec3();
            t.rotation = rotation;
        }
        if let Some(c) = world.get_mut::<CameraFollow3d>(camera) {
            *c = follow;
        }
    }
}

fn target_position(world: &World, target: Entity) -> Option<DVec3> {
    if world.parent(target).is_none() {
        return world.get::<Transform>(target).map(|t| t.translation);
    }
    world.get::<GlobalTransform>(target).map(|g| g.translation)
}
