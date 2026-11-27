//! 3D 물리 (M11, 계획 `docs/plans/physics3d-audio.md`): `rapier3d`를 M7 2D 물리와 같은 모양의 컴포넌트로 감싼다.
//!
//! ```ignore
//! world.spawn((Transform::from_xyz(0.0, 5.0, 0.0), Collider3d::cuboid(1.0, 1.0, 1.0), RigidBody3d::dynamic()));
//! world.spawn((Transform::default(), Collider3d::cuboid(20.0, 0.2, 20.0)));   // 강체 없음 = 움직이지 않는 바닥
//!
//! fn hits(events: Res<CollisionEvents3d>) {
//!     for hit in &events.started { /* hit.a, hit.b, hit.impact_speed (m/s) */ }
//! }
//! ```
//!
//! | 이 엔진 | 2D (M7) | UE 대응 |
//! |---|---|---|
//! | [`Collider3d`] (`Ball`·`Cuboid`·`Capsule`·`Cylinder`, 오프셋) | `Collider` | Sphere/Box/Capsule Collision |
//! | [`RigidBody3d`] (`Dynamic`·`Kinematic`·`Static`) | `RigidBody` | Simulate Physics, Mobility |
//! | [`Velocity3d`] | `Velocity` | `GetPhysicsLinearVelocity` |
//! | [`PhysicsMaterial3d`] | `PhysicsMaterial` | Physical Material |
//! | `layers`·`mask` 비트 | 같음 | Collision 채널·프리셋 |
//! | [`CollisionEvents3d`] `started`/`ended` | `CollisionEvents` | `OnComponentHit`·`OnBeginOverlap` / `EndOverlap` |
//! | [`PhysicsWorld3d::raycast`] | `PhysicsWorld::raycast` | `LineTraceByChannel` |
//! | `physics3d.debug {"colliders": true}` | `physics.debug` | `show collision` |
//!
//! 실행 위치: 고정 틱(`FixedUpdate`)마다 한 번. 이벤트는 프레임 시작(`First`)에 비운다.
//! 단위는 m·kg·초, 중력은 -Y. rapier는 f32, `Transform`은 f64라 경계에서 바꾼다 (원점에서 수 km 안은 충분).
//! 결정성: `enhanced-determinism`(libm 수학)이라 같은 입력이면 OS가 달라도 같은 결과. 물체는 엔티티 번호순으로 넣는다.

mod commands;
mod sim;
#[cfg(test)]
mod tests;

use engine_app::{App, Plugin, Stage};
use engine_command::CommandAppExt;
use engine_ecs::{Component, Entity, Res, ResMut};
use engine_graphics::{Color, DebugDraw};
use engine_reflect::Reflect;
use engine_scene::SceneAppExt;
use glam::{DVec3, Vec3};

pub use commands::{
    Physics3dContacts, Physics3dDebug, Physics3dOverlap, Physics3dRaycast, Physics3dRestore,
    Physics3dSnapshot, SavedStates3d,
};
pub use sim::{PhysicsState3d, PhysicsWorld3d, RayHit3d, WireShape, physics3d_step};

/// 콜라이더 모양 (엔티티 기준, `Transform`의 회전·스케일이 적용된다). 길이는 m.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub enum Shape3d {
    /// 구
    Ball {
        /// 반지름
        radius: f32,
    },
    /// 상자
    Cuboid {
        /// 반 크기 (x, y, z)
        half: Vec3,
    },
    /// 캡슐 (Y축으로 선 알약 모양, 캐릭터)
    Capsule {
        /// 가운데 원기둥 높이의 반 (전체 높이 = 2 × (`half_height` + `radius`))
        half_height: f32,
        /// 반지름
        radius: f32,
    },
    /// 원기둥 (Y축)
    Cylinder {
        /// 높이의 반
        half_height: f32,
        /// 반지름
        radius: f32,
    },
}

impl Default for Shape3d {
    fn default() -> Self {
        Self::Ball { radius: 0.5 }
    }
}

/// 3D 충돌 모양. 같은 엔티티의 `Transform`을 따라간다.
///
/// 두 콜라이더는 `a.layers & b.mask != 0` **이고** `b.layers & a.mask != 0`일 때만 서로 본다 (2D와 같음).
/// `RigidBody3d`가 없으면 움직이지 않는 물체(바닥·벽)다. 자식 엔티티의 콜라이더는 부모를 따라 움직이며 밀리지 않는다.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct Collider3d {
    /// 모양
    pub shape: Shape3d,
    /// 엔티티 위치에서의 오프셋 (로컬, 스케일 적용)
    pub offset: Vec3,
    /// 이 콜라이더가 속한 레이어 (비트)
    pub layers: u32,
    /// 부딪힐 상대 레이어 (비트)
    pub mask: u32,
    /// 센서: 겹침만 알리고 밀어내지 않는다 (트리거 볼륨)
    pub sensor: bool,
}

impl Default for Collider3d {
    fn default() -> Self {
        Self {
            shape: Shape3d::default(),
            offset: Vec3::ZERO,
            layers: 1,
            mask: u32::MAX,
            sensor: false,
        }
    }
}

impl Collider3d {
    /// 구 콜라이더.
    #[must_use]
    pub fn ball(radius: f32) -> Self {
        Self {
            shape: Shape3d::Ball { radius },
            ..Self::default()
        }
    }

    /// 상자 콜라이더 (전체 너비·높이·깊이).
    #[must_use]
    pub fn cuboid(width: f32, height: f32, depth: f32) -> Self {
        Self {
            shape: Shape3d::Cuboid {
                half: Vec3::new(width, height, depth) * 0.5,
            },
            ..Self::default()
        }
    }

    /// 캡슐 콜라이더 (Y축, 전체 높이와 반지름).
    #[must_use]
    pub fn capsule(height: f32, radius: f32) -> Self {
        Self {
            shape: Shape3d::Capsule {
                half_height: (height * 0.5 - radius).max(0.0),
                radius,
            },
            ..Self::default()
        }
    }

    /// 원기둥 콜라이더 (Y축, 전체 높이와 반지름).
    #[must_use]
    pub fn cylinder(height: f32, radius: f32) -> Self {
        Self {
            shape: Shape3d::Cylinder {
                half_height: height * 0.5,
                radius,
            },
            ..Self::default()
        }
    }

    /// 레이어와 상대 레이어를 정한다.
    #[must_use]
    pub fn layers(mut self, layers: u32, mask: u32) -> Self {
        self.layers = layers;
        self.mask = mask;
        self
    }

    /// 센서로 만든다.
    #[must_use]
    pub fn sensor(mut self) -> Self {
        self.sensor = true;
        self
    }

    /// 두 콜라이더가 서로 보는지 (레이어 검사).
    #[must_use]
    pub fn interacts(&self, other: &Self) -> bool {
        self.layers & other.mask != 0 && other.layers & self.mask != 0
    }
}

/// 강체 종류.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BodyKind3d {
    /// 힘·충돌로 움직인다
    #[default]
    Dynamic,
    /// 게임이 정한 `Velocity3d`로만 움직이고, 밀리지 않는다 (움직이는 발판, 문)
    Kinematic,
    /// 움직이지 않는다 (`RigidBody3d` 없는 콜라이더와 같음)
    Static,
}

/// 3D 강체. 같은 엔티티에 [`Collider3d`]가 있어야 한다.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct RigidBody3d {
    /// 종류
    pub kind: BodyKind3d,
    /// 중력 배율 (0이면 중력 없음)
    pub gravity_scale: f32,
    /// 선속도 감쇠
    pub linear_damping: f32,
    /// 각속도 감쇠
    pub angular_damping: f32,
    /// 회전하지 않는다 (캐릭터)
    pub lock_rotation: bool,
    /// 연속 충돌 검사: 빠른 물체가 얇은 벽을 뚫지 않는다 (총알, 던진 공)
    pub ccd: bool,
}

impl Default for RigidBody3d {
    fn default() -> Self {
        Self {
            kind: BodyKind3d::Dynamic,
            gravity_scale: 1.0,
            linear_damping: 0.0,
            angular_damping: 0.0,
            lock_rotation: false,
            ccd: false,
        }
    }
}

impl RigidBody3d {
    /// 움직이는 강체.
    #[must_use]
    pub fn dynamic() -> Self {
        Self::default()
    }

    /// 게임이 속도로 움직이는 강체.
    #[must_use]
    pub fn kinematic() -> Self {
        Self {
            kind: BodyKind3d::Kinematic,
            ..Self::default()
        }
    }

    /// 움직이지 않는 강체.
    #[must_use]
    pub fn fixed() -> Self {
        Self {
            kind: BodyKind3d::Static,
            ..Self::default()
        }
    }

    /// 연속 충돌 검사를 켠다.
    #[must_use]
    pub fn with_ccd(mut self) -> Self {
        self.ccd = true;
        self
    }
}

/// 3D 속도. 동적 강체에 없으면 물리가 붙인다. 게임·AI가 값을 바꾸면 다음 틱에 그 속도로 바뀐다.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct Velocity3d {
    /// 선속도 (m/s)
    pub linear: Vec3,
    /// 각속도 (라디안/초, 축 벡터)
    pub angular: Vec3,
}

/// 표면 성질 (없으면 기본값).
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct PhysicsMaterial3d {
    /// 밀도 (질량 = 부피 × 밀도). 기본 1
    pub density: f32,
    /// 마찰 (0 = 얼음, 1 = 고무)
    pub friction: f32,
    /// 반발 (0 = 튀지 않음, 1 = 그대로 튐)
    pub restitution: f32,
}

impl Default for PhysicsMaterial3d {
    fn default() -> Self {
        Self {
            density: 1.0,
            friction: 0.5,
            restitution: 0.0,
        }
    }
}

/// 두 콜라이더가 닿아 있는 상태 하나. `a`의 엔티티 번호가 `b`보다 작다.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Collision3d {
    /// 엔티티 (번호가 작은 쪽)
    pub a: Entity,
    /// 엔티티 (번호가 큰 쪽)
    pub b: Entity,
    /// 단위 법선, a → b (센서는 0)
    pub normal: Vec3,
    /// 대표 접촉점 (월드)
    pub point: DVec3,
    /// 파고든 깊이 (m, 닿기 직전이면 음수)
    pub depth: f32,
    /// 둘 중 하나라도 센서인지
    pub sensor: bool,
    /// 닿기 시작할 때 법선 방향 상대 속도 (m/s, 충돌음 크기). 계속 닿아 있는 동안은 처음 값
    pub impact_speed: f32,
}

impl Collision3d {
    /// `entity`의 상대. `entity`가 이 쌍에 없으면 `None`.
    #[must_use]
    pub fn other(&self, entity: Entity) -> Option<Entity> {
        if self.a == entity {
            Some(self.b)
        } else if self.b == entity {
            Some(self.a)
        } else {
            None
        }
    }

    fn key(&self) -> (u64, u64) {
        (self.a.to_bits(), self.b.to_bits())
    }
}

/// 이번 프레임의 3D 충돌 이벤트 (프레임 시작에 비운다). 고정 틱이 여러 번 돌았으면 모두 쌓인다.
#[derive(Debug, Default)]
pub struct CollisionEvents3d {
    /// 닿기 시작한 쌍 (`OnComponentHit` / `OnBeginOverlap`)
    pub started: Vec<Collision3d>,
    /// 떨어진 쌍 (`OnEndOverlap`). 한쪽이 지워져도 온다
    pub ended: Vec<(Entity, Entity)>,
}

impl CollisionEvents3d {
    /// `entity`가 닿기 시작한 상대들.
    pub fn started_with(
        &self,
        entity: Entity,
    ) -> impl Iterator<Item = (Entity, &Collision3d)> + '_ {
        self.started
            .iter()
            .filter_map(move |c| c.other(entity).map(|o| (o, c)))
    }
}

/// 3D 물리 설정 리소스.
#[derive(Debug, Clone)]
pub struct PhysicsSettings3d {
    /// 중력 (m/s²)
    pub gravity: Vec3,
    /// 솔버 반복 횟수 (높을수록 쌓기가 단단하다, rapier 기본 4)
    pub solver_iterations: u32,
    /// 콜라이더·접촉점을 디버그 선으로 그린다 (`physics3d.debug`)
    pub debug_colliders: bool,
}

impl Default for PhysicsSettings3d {
    fn default() -> Self {
        Self {
            gravity: Vec3::new(0.0, -9.81, 0.0),
            solver_iterations: 4,
            debug_colliders: false,
        }
    }
}

/// `First`: 지난 프레임의 이벤트를 비운다.
fn clear_events(mut events: ResMut<CollisionEvents3d>) {
    events.started.clear();
    events.ended.clear();
}

/// `PostUpdate`: 켜져 있으면 콜라이더(초록, 센서 하늘색, 잠든 강체 회색)와 접촉점·법선(빨강)을 그린다.
fn draw_colliders(
    settings: Res<PhysicsSettings3d>,
    physics: Res<PhysicsWorld3d>,
    mut draw: ResMut<DebugDraw>,
) {
    if !settings.debug_colliders {
        return;
    }
    for wire in physics.wires() {
        let color = if wire.sensor {
            Color::rgba(0.3, 0.85, 1.0, 1.0)
        } else if wire.sleeping {
            Color::rgba(0.55, 0.6, 0.55, 1.0)
        } else {
            Color::rgba(0.3, 1.0, 0.4, 1.0)
        };
        sim::draw_wire(&mut draw, &wire, color);
    }
    let red = Color::rgba(1.0, 0.25, 0.25, 1.0);
    for contact in physics.contacts() {
        draw.sphere3(contact.point, 0.04, red);
        draw.line3(
            contact.point,
            contact.point + contact.normal.as_dvec3() * 0.3,
            red,
        );
    }
}

/// 3D 물리 기능: 컴포넌트 등록, 고정 틱 rapier 진행, 이벤트, `physics3d.*` 명령.
#[derive(Debug, Clone, Copy, Default)]
pub struct Physics3dPlugin;

impl Plugin for Physics3dPlugin {
    fn build(&self, app: &mut App) {
        app.register_component::<Collider3d>()
            .register_component::<RigidBody3d>()
            .register_component::<Velocity3d>()
            .register_component::<PhysicsMaterial3d>()
            .insert_resource(PhysicsSettings3d::default())
            .insert_resource(PhysicsWorld3d::default())
            .insert_resource(CollisionEvents3d::default())
            .insert_resource(SavedStates3d::default())
            .add_systems(Stage::First, clear_events)
            .add_systems(Stage::FixedUpdate, physics3d_step)
            .add_systems(Stage::PostUpdate, draw_colliders)
            .register_command::<Physics3dRaycast>()
            .register_command::<Physics3dOverlap>()
            .register_command::<Physics3dContacts>()
            .register_command::<Physics3dDebug>()
            .register_command::<Physics3dSnapshot>()
            .register_command::<Physics3dRestore>();
    }
}
