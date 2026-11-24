//! 2D 물리 (M7, 계획 `docs/plans/physics.md`): 콜라이더, 겹침 이벤트, 광선·겹침 질의, 강체([`dynamics`]).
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
//!
//! | 이 엔진 | UE 대응 |
//! |---|---|
//! | [`Collider`] (`Circle`·`Box`, 오프셋) | Sphere/Box Collision 컴포넌트 |
//! | `layers`·`mask` 비트 | Collision 채널·프리셋 (Object Type + Response) |
//! | `sensor` | Generate Overlap Events, 응답 Overlap |
//! | [`CollisionEvents`] `started`/`ended` | `OnComponentBeginOverlap` / `EndOverlap` |
//! | [`PhysicsWorld::touching`] | `GetOverlappingActors` |
//! | [`PhysicsWorld::raycast`] | `LineTraceByChannel` |
//! | Luau `on_collision_start(self, other)` | 블루프린트 `OnBeginOverlap` 이벤트 |
//! | `physics.debug {"colliders": true}` | `show collision` |
//!
//! 실행 위치: 고정 틱(`FixedUpdate`)마다 한 번. 이벤트는 프레임 시작(`First`)에 비우므로, 같은 프레임의
//! `Update`·`PostUpdate`에서 읽는다. 위치는 그 틱 시점의 `Transform`(자식은 직전 `GlobalTransform`)이다.
//! 결정성: 물체는 엔티티 번호순, 쌍은 정렬, 계산은 사칙연산·`sqrt`만 (`geometry` 참고).

mod broad;
mod commands;
#[cfg(test)]
mod determinism_tests;
pub mod dynamics;
pub mod geometry;
#[cfg(feature = "script")]
mod script;
#[cfg(test)]
mod tests;

use engine_app::{App, Plugin, Stage};
use engine_command::CommandAppExt;
use engine_ecs::{ChildOf, Component, Entity, Res, ResMut, World};
use engine_graphics::{Color, DebugDraw};
use engine_reflect::Reflect;
use engine_scene::SceneAppExt;
use engine_transform::{GlobalTransform, Transform};
use glam::{DVec2, DVec3, Quat, Vec3};

pub use commands::{
    PhysicsContacts, PhysicsDebug, PhysicsOverlap, PhysicsRaycast, PhysicsRestore, PhysicsSnapshot,
    SavedStates,
};
pub use dynamics::{BodyKind, PhysicsMaterial, RigidBody, SleepState, SolverSettings, Velocity};
pub use geometry::{Aabb, ContactPoint, Manifold, RayHit, WorldShape};

use crate::broad::Grid;
use crate::dynamics::{Solver, SolverContact};

/// 콜라이더 모양 (엔티티 기준, `Transform`의 회전·스케일이 적용된다).
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub enum Shape {
    /// 원
    Circle {
        /// 반지름
        radius: f64,
    },
    /// 상자 (회전 가능)
    Box {
        /// 반 크기 (가로 반, 세로 반)
        half: DVec2,
    },
}

impl Default for Shape {
    fn default() -> Self {
        Self::Circle { radius: 8.0 }
    }
}

/// 충돌 모양. 같은 엔티티의 `Transform`을 따라간다.
///
/// 두 콜라이더는 `a.layers & b.mask != 0` **이고** `b.layers & a.mask != 0`일 때만 서로 본다
/// (UE의 Object Type과 채널 응답을 비트로 쓴 것).
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct Collider {
    /// 모양
    pub shape: Shape,
    /// 엔티티 위치에서의 오프셋 (로컬, 회전·스케일 적용)
    pub offset: DVec2,
    /// 이 콜라이더가 속한 레이어 (비트)
    pub layers: u32,
    /// 부딪힐 상대 레이어 (비트)
    pub mask: u32,
    /// 센서: 겹침만 알리고 밀어내지 않는다 (강체 단계부터 의미가 있다)
    pub sensor: bool,
}

impl Default for Collider {
    fn default() -> Self {
        Self {
            shape: Shape::default(),
            offset: DVec2::ZERO,
            layers: 1,
            mask: u32::MAX,
            sensor: false,
        }
    }
}

impl Collider {
    /// 원 콜라이더.
    #[must_use]
    pub fn circle(radius: f64) -> Self {
        Self {
            shape: Shape::Circle { radius },
            ..Self::default()
        }
    }

    /// 상자 콜라이더 (전체 너비·높이).
    #[must_use]
    pub fn rect(width: f64, height: f64) -> Self {
        Self {
            shape: Shape::Box {
                half: DVec2::new(width * 0.5, height * 0.5),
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

    /// 월드 위치·회전·스케일을 적용한 도형.
    #[must_use]
    pub fn world_shape(&self, translation: DVec3, rotation: Quat, scale: Vec3) -> WorldShape {
        // 회전은 x축이 어디를 보는지(cos, sin)로만 쓴다 — 삼각함수 없이 사원수에서 바로 (결정성)
        let q = rotation.as_dquat();
        let axis = DVec2::new(
            1.0 - 2.0 * (q.y * q.y + q.z * q.z),
            2.0 * (q.x * q.y + q.w * q.z),
        );
        let length = axis.length();
        let axis = if length > 1e-12 {
            axis / length
        } else {
            DVec2::X
        };
        let s = scale.as_dvec3().truncate();
        let local = self.offset * s;
        let center =
            translation.truncate() + axis * local.x + DVec2::new(-axis.y, axis.x) * local.y;
        match self.shape {
            Shape::Circle { radius } => WorldShape::Circle {
                center,
                radius: radius * s.x.abs().max(s.y.abs()),
            },
            Shape::Box { half } => WorldShape::Box {
                center,
                axis,
                half: half * s.abs(),
            },
        }
    }
}

/// 두 콜라이더가 닿아 있는 상태 하나. `a`의 엔티티 번호가 `b`보다 작다.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Collision {
    /// 엔티티 (번호가 작은 쪽)
    pub a: Entity,
    /// 엔티티 (번호가 큰 쪽)
    pub b: Entity,
    /// 단위 법선, a → b
    pub normal: DVec2,
    /// 파고든 깊이
    pub depth: f64,
    /// 대표 접촉점
    pub point: DVec2,
    /// 둘 중 하나라도 센서인지
    pub sensor: bool,
}

impl Collision {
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

/// 이번 프레임의 충돌 이벤트 (프레임 시작에 비운다). 고정 틱이 여러 번 돌았으면 모두 쌓인다.
#[derive(Debug, Default)]
pub struct CollisionEvents {
    /// 닿기 시작한 쌍 (`OnBeginOverlap`)
    pub started: Vec<Collision>,
    /// 떨어진 쌍 (`OnEndOverlap`). 한쪽이 지워져도 온다
    pub ended: Vec<(Entity, Entity)>,
}

impl CollisionEvents {
    /// `entity`가 닿기 시작한 상대들.
    pub fn started_with(&self, entity: Entity) -> impl Iterator<Item = (Entity, &Collision)> + '_ {
        self.started
            .iter()
            .filter_map(move |c| c.other(entity).map(|o| (o, c)))
    }
}

/// 물리 설정 리소스.
#[derive(Debug, Clone)]
pub struct PhysicsSettings {
    /// 넓은 단계 격자 칸 크기 (월드 단위). 흔한 물체 크기의 2~4배가 적당
    pub cell_size: f64,
    /// 콜라이더·접촉점을 디버그 선으로 그린다 (`physics.debug`)
    pub debug_colliders: bool,
    /// 강체 계산 (중력, 반복 횟수, 잠자기 등)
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

/// 마지막 물리 틱에서 본 물체 하나.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Body {
    /// 엔티티
    pub entity: Entity,
    /// 월드 도형
    pub shape: WorldShape,
    /// 레이어
    pub layers: u32,
    /// 상대 레이어
    pub mask: u32,
    /// 센서인지
    pub sensor: bool,
}

/// 되감기용 물리 내부 상태: 마지막 틱의 물체·접촉 목록, 웜 스타트 충격량 (컴포넌트 밖에 있는 것 전부).
///
/// 월드의 컴포넌트(`Transform`, `Velocity`, `SleepState` ...)는 `engine_scene::capture_state`가 따로 저장한다.
/// 둘을 함께 되돌리면 같은 입력에서 비트 단위로 같은 결과가 나온다 (계획 A3, M8 예측의 기반).
#[derive(Debug, Clone, Default)]
pub struct PhysicsState {
    bodies: Vec<Body>,
    contacts: Vec<Collision>,
    solver: Vec<SolverContact>,
    steps: u64,
}

/// 물리 상태 리소스: 마지막 틱의 물체·접촉 목록과 질의 함수. 틱 사이 버퍼를 재사용한다.
#[derive(Debug, Default)]
pub struct PhysicsWorld {
    bodies: Vec<Body>,
    aabbs: Vec<Aabb>,
    grid: Grid,
    pairs: Vec<(u32, u32)>,
    contacts: Vec<Collision>,
    previous: Vec<Collision>,
    /// 센서가 아닌 접촉 (강체 계산 입력)
    manifolds: Vec<(usize, usize, Manifold, (u64, u64))>,
    solver: Solver,
    steps: u64,
}

impl PhysicsWorld {
    /// 되감기용 내부 상태를 저장한다.
    #[must_use]
    pub fn save_state(&self) -> PhysicsState {
        PhysicsState {
            bodies: self.bodies.clone(),
            contacts: self.contacts.clone(),
            solver: self.solver.saved_contacts(),
            steps: self.steps,
        }
    }

    /// 저장한 내부 상태로 되돌린다 (월드 컴포넌트는 `engine_scene::restore_state`로 함께 되돌린다).
    pub fn restore_state(&mut self, state: &PhysicsState) {
        self.bodies.clone_from(&state.bodies);
        self.contacts.clone_from(&state.contacts);
        self.solver.restore_contacts(&state.solver);
        self.steps = state.steps;
    }

    /// 지금 닿아 있는 쌍 전체 (엔티티 번호순).
    #[must_use]
    pub fn contacts(&self) -> &[Collision] {
        &self.contacts
    }

    /// `entity`와 지금 닿아 있는 상대들 (`GetOverlappingActors`).
    pub fn touching(&self, entity: Entity) -> impl Iterator<Item = (Entity, &Collision)> + '_ {
        self.contacts
            .iter()
            .filter_map(move |c| c.other(entity).map(|o| (o, c)))
    }

    /// 마지막 틱의 물체 목록 (엔티티 번호순).
    #[must_use]
    pub fn bodies(&self) -> &[Body] {
        &self.bodies
    }

    /// 지금까지 돈 물리 틱 수.
    #[must_use]
    pub fn steps(&self) -> u64 {
        self.steps
    }

    /// 마지막 틱의 넓은 단계 후보 쌍 수 (통계).
    #[must_use]
    pub fn candidate_pairs(&self) -> usize {
        self.pairs.len()
    }

    /// 깨어 있는 동적 강체 수 (통계).
    #[must_use]
    pub fn awake_bodies(&self) -> usize {
        self.solver.awake_count()
    }

    /// 마지막 틱에 강체 계산이 푼 접촉 수 (통계).
    #[must_use]
    pub fn solved_contacts(&self) -> usize {
        self.solver.contact_count()
    }

    /// 광선을 쏴서 가장 가까운 물체 (`LineTraceByChannel`). `dir`은 길이가 0이 아니면 된다.
    /// `mask`와 겹치는 레이어의 물체만 본다. 센서도 맞는다.
    #[must_use]
    pub fn raycast(
        &self,
        origin: DVec2,
        dir: DVec2,
        max: f64,
        mask: u32,
    ) -> Option<(Entity, RayHit)> {
        let length = dir.length();
        if length <= 1e-12 {
            return None;
        }
        let dir = dir / length;
        let mut best: Option<(Entity, RayHit)> = None;
        for body in &self.bodies {
            if body.layers & mask == 0 {
                continue;
            }
            let limit = best.map_or(max, |(_, hit)| hit.distance);
            if let Some(hit) = geometry::raycast(&body.shape, origin, dir, limit)
                && best.is_none_or(|(_, b)| hit.distance < b.distance)
            {
                best = Some((body.entity, hit));
            }
        }
        best
    }

    /// 원과 겹치는 물체들 (엔티티 번호순).
    #[must_use]
    pub fn overlap_circle(&self, center: DVec2, radius: f64, mask: u32) -> Vec<Entity> {
        let probe = WorldShape::Circle { center, radius };
        self.bodies
            .iter()
            .filter(|b| b.layers & mask != 0 && geometry::collide(&probe, &b.shape).is_some())
            .map(|b| b.entity)
            .collect()
    }

    /// 월드에서 콜라이더를 모은다 (엔티티 번호순).
    fn gather(&mut self, world: &mut World) {
        self.bodies.clear();
        for (entity, collider, transform) in world.query::<(Entity, &Collider, &Transform)>() {
            self.bodies.push(Body {
                entity,
                shape: collider.world_shape(
                    transform.translation,
                    transform.rotation,
                    transform.scale,
                ),
                layers: collider.layers,
                mask: collider.mask,
                sensor: collider.sensor,
            });
        }
        // 자식은 부모를 따라가므로 전역 트랜스폼으로 다시 계산한다 (직전 프레임 값)
        for body in &mut self.bodies {
            if world.get::<ChildOf>(body.entity).is_none() {
                continue;
            }
            let (Some(global), Some(collider)) = (
                world.get::<GlobalTransform>(body.entity),
                world.get::<Collider>(body.entity),
            ) else {
                continue;
            };
            body.shape = collider.world_shape(global.translation, global.rotation, global.scale);
        }
        self.bodies.sort_by_key(|b| b.entity.to_bits());
    }

    /// 겹침 판정 → 이번 접촉 목록. 이벤트는 직전 목록과 비교해 만든다.
    fn detect(&mut self, cell_size: f64, events: &mut CollisionEvents) {
        self.aabbs.clear();
        self.aabbs
            .extend(self.bodies.iter().map(|b| b.shape.aabb()));
        self.grid.pairs(&self.aabbs, cell_size, &mut self.pairs);
        std::mem::swap(&mut self.previous, &mut self.contacts);
        self.contacts.clear();
        self.manifolds.clear();
        for &(i, j) in &self.pairs {
            let (Some(a), Some(b)) = (self.bodies.get(i as usize), self.bodies.get(j as usize))
            else {
                continue;
            };
            if a.layers & b.mask == 0 || b.layers & a.mask == 0 {
                continue;
            }
            if let Some(manifold) = geometry::collide(&a.shape, &b.shape) {
                if !a.sensor && !b.sensor {
                    self.manifolds.push((
                        i as usize,
                        j as usize,
                        manifold,
                        (a.entity.to_bits(), b.entity.to_bits()),
                    ));
                }
                self.contacts.push(Collision {
                    a: a.entity,
                    b: b.entity,
                    normal: manifold.normal,
                    depth: manifold.depth(),
                    point: manifold.point(),
                    sensor: a.sensor || b.sensor,
                });
            }
        }
        // 두 목록 모두 (a, b) 엔티티 번호순 → 한 번 훑어 차이를 낸다
        let (mut n, mut o) = (0, 0);
        while n < self.contacts.len() || o < self.previous.len() {
            let new = self.contacts.get(n);
            let old = self.previous.get(o);
            match (new, old) {
                (Some(c), Some(p)) if c.key() == p.key() => {
                    n += 1;
                    o += 1;
                }
                (Some(c), Some(p)) if c.key() < p.key() => {
                    events.started.push(*c);
                    n += 1;
                }
                (Some(c), None) => {
                    events.started.push(*c);
                    n += 1;
                }
                (_, Some(p)) => {
                    events.ended.push((p.a, p.b));
                    o += 1;
                }
                (None, None) => break,
            }
        }
        self.steps += 1;
    }
}

/// `FixedUpdate`: 콜라이더를 모아 겹침을 판정하고 이벤트를 쌓은 뒤, 강체를 한 틱 움직인다.
pub fn physics_step(world: &mut World) {
    let Some(mut physics) = world.remove_resource::<PhysicsWorld>() else {
        return;
    };
    let mut events = world
        .remove_resource::<CollisionEvents>()
        .unwrap_or_default();
    let settings = world
        .resource::<PhysicsSettings>()
        .cloned()
        .unwrap_or_default();
    let dt = world
        .resource::<engine_time::Time>()
        .map_or(0.0, engine_time::Time::fixed_delta_secs_f64);
    let (started_before, ended_before) = (events.started.len(), events.ended.len());
    Solver::prepare(world);
    physics.gather(world);
    physics.detect(settings.cell_size, &mut events);
    let PhysicsWorld {
        bodies,
        manifolds,
        solver,
        ..
    } = &mut physics;
    solver.gather(world, bodies);
    solver.step(dt, &settings.solver, manifolds);
    solver.write_back(world, bodies);
    #[cfg(feature = "script")]
    script::queue_callbacks(
        world,
        &events.started[started_before..],
        &events.ended[ended_before..],
    );
    #[cfg(not(feature = "script"))]
    let _ = (started_before, ended_before);
    world.insert_resource(events);
    world.insert_resource(physics);
}

/// `First`: 지난 프레임의 이벤트를 비운다.
fn clear_events(mut events: ResMut<CollisionEvents>) {
    events.started.clear();
    events.ended.clear();
}

/// `PostUpdate`: 켜져 있으면 콜라이더(초록, 센서는 하늘색)와 접촉점·법선(빨강)을 그린다.
fn draw_colliders(
    settings: Res<PhysicsSettings>,
    physics: Res<PhysicsWorld>,
    mut draw: ResMut<DebugDraw>,
) {
    if !settings.debug_colliders {
        return;
    }
    for body in physics.bodies() {
        let color = if body.sensor {
            Color::rgba(0.3, 0.85, 1.0, 1.0)
        } else {
            Color::rgba(0.3, 1.0, 0.4, 1.0)
        };
        match body.shape {
            WorldShape::Circle { center, radius } => draw.circle(center, radius, color),
            WorldShape::Box { .. } => {
                if let Some(corners) = body.shape.corners() {
                    for i in 0..4 {
                        draw.line(corners[i], corners[(i + 1) % 4], color);
                    }
                }
            }
        }
    }
    let red = Color::rgba(1.0, 0.25, 0.25, 1.0);
    for contact in physics.contacts() {
        draw.circle(contact.point, 1.5, red);
        draw.line(contact.point, contact.point + contact.normal * 8.0, red);
    }
}

/// 2D 물리 기능: `Collider` 등록, 고정 틱 겹침 판정, 이벤트, `physics.*` 명령, (스크립트가 있으면) Luau 콜백·함수.
#[derive(Debug, Clone, Copy, Default)]
pub struct PhysicsPlugin;

impl Plugin for PhysicsPlugin {
    fn build(&self, app: &mut App) {
        app.register_component::<Collider>()
            .register_component::<RigidBody>()
            .register_component::<Velocity>()
            .register_component::<PhysicsMaterial>()
            .register_component::<SleepState>()
            .insert_resource(PhysicsSettings::default())
            .insert_resource(PhysicsWorld::default())
            .insert_resource(CollisionEvents::default())
            .add_systems(Stage::First, clear_events)
            .add_systems(Stage::FixedUpdate, physics_step)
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
