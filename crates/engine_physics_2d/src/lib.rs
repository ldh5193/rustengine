//! 2D 물리: 콜라이더, 겹침 이벤트, 광선·겹침 질의, 강체([`dynamics`]). 고정 틱마다 돈다.
//!
//! 강체: `(Collider::rect(20.0, 20.0), RigidBody::dynamic())`를 붙이면 중력으로 떨어지고 쌓인다.
//!
//! ```ignore
//! commands.spawn((Transform::from_xyz(0.0, 0.0, 0.0), Collider::circle(7.0).layers(ENEMY, PLAYER | BULLET)));
//!
//! fn hits(events: Res<CollisionEvents>, bullets: Query<&Bullet>) {
//!     for hit in &events.started {          // 이번 프레임에 닿기 시작한 쌍
//!         if bullets.contains(hit.a) { /* hit.b가 맞았다 */ }
//!     }
//! }
//! ```

mod broad;
mod character;
#[cfg(test)]
mod character_tests;
mod collider;
mod commands;
#[cfg(test)]
mod determinism_tests;
pub mod dynamics;
mod events;
pub mod geometry;
#[cfg(test)]
mod joint_tests;
mod joints;
pub mod polygon;
#[cfg(feature = "script")]
mod script;
mod step;
#[cfg(test)]
mod tests;
mod world;

use engine_app::{App, Plugin, Stage};
use engine_command::CommandAppExt;
use engine_scene::SceneAppExt;

pub use character::{CharacterController2d, CharacterState, PhysicsCharacter};
pub use collider::{Collider, Shape};
pub use commands::{
    PhysicsContacts, PhysicsDebug, PhysicsJoints, PhysicsOverlap, PhysicsRaycast, PhysicsRestore,
    PhysicsSnapshot, SavedStates,
};
pub use dynamics::{BodyKind, PhysicsMaterial, RigidBody, SleepState, SolverSettings, Velocity};
pub use events::{Collision, CollisionEvents};
pub use geometry::{Aabb, ContactPoint, Manifold, RayHit, WorldShape};
pub use joints::{Joint2d, JointCache, JointKind};
pub use polygon::Poly;
pub use step::physics_step;
pub use world::{Body, PhysicsState, PhysicsWorld, RayFilter, one_way_blocks};

use crate::step::clear_events;
use crate::step::draw_colliders;

/// 물리 설정 리소스.
#[derive(Debug, Clone)]
pub struct PhysicsSettings {
    /// 넓은 단계 격자 칸 크기 (월드 단위)
    pub cell_size: f64,
    /// 콜라이더·접촉점을 디버그 선으로 그린다 (`physics.debug`)
    pub debug_colliders: bool,
    /// 강체 계산 설정
    pub solver: SolverSettings,
}

impl Default for PhysicsSettings {
    fn default() -> Self {
        Self {
            cell_size: 64.0,
            debug_colliders: false,
            solver: SolverSettings::default(),
        }
    }
}

/// 2D 물리 기능: `Collider` 등록, 고정 틱 판정, 이벤트, `physics.*` 명령, Luau 콜백.
#[derive(Debug, Clone, Copy, Default)]
pub struct PhysicsPlugin;

impl Plugin for PhysicsPlugin {
    fn build(&self, app: &mut App) {
        app.register_component::<Collider>()
            .register_component::<Joint2d>()
            .register_command::<PhysicsJoints>()
            .register_component::<RigidBody>()
            .register_component::<Velocity>()
            .register_component::<PhysicsMaterial>()
            .register_component::<SleepState>()
            .insert_resource(PhysicsSettings::default())
            .insert_resource(PhysicsWorld::default())
            .insert_resource(CollisionEvents::default())
            .add_systems(Stage::First, clear_events)
            .register_component::<CharacterController2d>()
            .register_command::<PhysicsCharacter>()
            .add_systems(Stage::FixedUpdate, physics_step)
            .add_systems(Stage::FixedUpdate, character::move_characters)
            .add_systems(Stage::PostUpdate, draw_colliders)
            .register_command::<PhysicsRaycast>()
            .register_command::<PhysicsOverlap>()
            .register_command::<PhysicsContacts>()
            .register_command::<PhysicsDebug>()
            .register_command::<PhysicsSnapshot>()
            .register_command::<PhysicsRestore>()
            .insert_resource(SavedStates::default());
        #[cfg(feature = "script")]
        script::install(app);
    }
}
