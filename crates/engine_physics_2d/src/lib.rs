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
mod commands;
#[cfg(test)]
mod determinism_tests;
pub mod dynamics;
pub mod geometry;
#[cfg(test)]
mod joint_tests;
mod joints;
pub mod polygon;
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

pub use character::{CharacterController2d, CharacterState, PhysicsCharacter};
pub use commands::{
    PhysicsContacts, PhysicsDebug, PhysicsJoints, PhysicsOverlap, PhysicsRaycast, PhysicsRestore,
    PhysicsSnapshot, SavedStates,
};
pub use dynamics::{BodyKind, PhysicsMaterial, RigidBody, SleepState, SolverSettings, Velocity};
pub use geometry::{Aabb, ContactPoint, Manifold, RayHit, WorldShape};
pub use joints::{Joint2d, JointCache, JointKind};
pub use polygon::Poly;

use crate::broad::Grid;
use crate::dynamics::{Solver, SolverContact};

/// 콜라이더 모양 (엔티티 기준, `Transform`의 회전·스케일이 적용된다).
#[derive(Reflect, Debug, Clone, PartialEq)]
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
    /// 세로 캡슐 (캐릭터용): 가운데 선분 반 길이 + 반지름. 전체 높이 = 2 × (`half_height` + `radius`)
    Capsule {
        /// 선분 반 길이
        half_height: f64,
        /// 반지름
        radius: f64,
    },
    /// 볼록 다각형 (꼭짓점, 엔티티 기준, 8개까지 — 오목하면 볼록 껍질)
    Polygon {
        /// 꼭짓점
        points: Vec<DVec2>,
    },
}

impl Default for Shape {
    fn default() -> Self {
        Self::Circle { radius: 8.0 }
    }
}

/// 충돌 모양. 두 콜라이더는 `a.layers & b.mask != 0`이고 `b.layers & a.mask != 0`일 때만 서로 본다.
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
    /// 센서: 겹침만 알리고 밀어내지 않는다
    pub sensor: bool,
    /// 한쪽 방향 발판: 위(로컬 +y)에서 내려오는 것만 막는다
    pub one_way: bool,
}

impl Default for Collider {
    fn default() -> Self {
        Self {
            shape: Shape::default(),
            offset: DVec2::ZERO,
            layers: 1,
            mask: u32::MAX,
            sensor: false,
            one_way: false,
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

    /// 볼록 다각형 콜라이더 (엔티티 기준 꼭짓점, 8개까지).
    #[must_use]
    pub fn polygon(points: &[DVec2]) -> Self {
        Self {
            shape: Shape::Polygon {
                points: points.to_vec(),
            },
            ..Self::default()
        }
    }

    /// 세로 캡슐 콜라이더 (전체 너비·높이, 높이 ≥ 너비).
    #[must_use]
    pub fn capsule(width: f64, height: f64) -> Self {
        let radius = width * 0.5;
        Self {
            shape: Shape::Capsule {
                half_height: (height * 0.5 - radius).max(0.0),
                radius,
            },
            ..Self::default()
        }
    }

    /// 한쪽 방향 발판으로 만든다.
    #[must_use]
    pub fn one_way(mut self) -> Self {
        self.one_way = true;
        self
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
        // 결정성을 위해 삼각함수 없이 사원수에서 바로 (cos, sin)을 얻는다.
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
        match &self.shape {
            &Shape::Circle { radius } => WorldShape::Circle {
                center,
                radius: radius * s.x.abs().max(s.y.abs()),
            },
            &Shape::Box { half } => WorldShape::Box {
                center,
                axis,
                half: half * s.abs(),
            },
            Shape::Polygon { points } => {
                let y = DVec2::new(-axis.y, axis.x);
                let world: Vec<DVec2> = points
                    .iter()
                    .map(|p| {
                        let v = (*p + self.offset) * s;
                        translation.truncate() + axis * v.x + y * v.y
                    })
                    .collect();
                WorldShape::Polygon {
                    poly: polygon::Poly::hull(&world),
                }
            }
            &Shape::Capsule {
                half_height,
                radius,
            } => {
                let up = DVec2::new(-axis.y, axis.x) * half_height * s.y.abs();
                WorldShape::Capsule {
                    a: center - up,
                    b: center + up,
                    radius: radius * s.x.abs(),
                }
            }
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

/// 이번 프레임의 충돌 이벤트 (프레임 시작에 비운다).
#[derive(Debug, Default)]
pub struct CollisionEvents {
    /// 닿기 시작한 쌍
    pub started: Vec<Collision>,
    /// 떨어진 쌍 (한쪽이 지워져도 온다)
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

/// 광선 거르기: 레이어, 센서를 맞힐지, 뺄 엔티티 (보통 쏘는 자신).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RayFilter {
    /// 볼 레이어 비트
    pub mask: u32,
    /// 센서도 맞는다
    pub sensors: bool,
    /// 이 엔티티는 지나친다
    pub exclude: Option<Entity>,
}

impl RayFilter {
    /// 레이어만 거른다 (센서 포함).
    #[must_use]
    pub fn mask(mask: u32) -> Self {
        Self {
            mask,
            sensors: true,
            exclude: None,
        }
    }

    /// 센서는 지나치고 `entity`를 뺀다.
    #[must_use]
    pub fn solid_except(entity: Entity) -> Self {
        Self {
            mask: u32::MAX,
            sensors: false,
            exclude: Some(entity),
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
    /// 한쪽 방향 발판인지
    pub one_way: bool,
}

impl Body {
    /// 한쪽 방향 발판이 막는 방향 (발판 로컬 +y).
    #[must_use]
    pub fn up(&self) -> DVec2 {
        match self.shape {
            WorldShape::Box { axis, .. } => DVec2::new(-axis.y, axis.x),
            _ => DVec2::Y,
        }
    }
}

/// 한쪽 방향 발판이 `normal`(발판 → 상대) 방향으로 닿은 상대를 막는지.
#[must_use]
pub fn one_way_blocks(platform: &Body, normal: DVec2) -> bool {
    normal.dot(platform.up()) > 0.7
}

/// 되감기용 물리 내부 상태 (월드 컴포넌트는 `engine_scene::capture_state`가 따로 저장).
#[derive(Debug, Clone, Default)]
pub struct PhysicsState {
    bodies: Vec<Body>,
    contacts: Vec<Collision>,
    solver: Vec<SolverContact>,
    settled: Vec<(u64, WorldShape)>,
    passing: Vec<(u64, u64)>,
    steps: u64,
}

/// 물리 상태 리소스: 마지막 틱의 물체·접촉 목록과 질의 함수.
#[derive(Debug, Default)]
pub struct PhysicsWorld {
    bodies: Vec<Body>,
    aabbs: Vec<Aabb>,
    fixed: Vec<bool>,
    grid: Grid,
    pairs: Vec<(u32, u32)>,
    contacts: Vec<Collision>,
    previous: Vec<Collision>,
    manifolds: Vec<(usize, usize, Manifold, (u64, u64))>,
    nested: Vec<bool>,
    /// 한쪽 방향 발판을 아래·옆에서 지나는 중인 쌍 (엔티티 번호, 정렬)
    passing: Vec<(u64, u64)>,
    passing_next: Vec<(u64, u64)>,
    disturbed: Vec<bool>,
    carried: Vec<Option<bool>>,
    /// 지난 틱이 끝났을 때의 도형 (다르면 밖에서 옮긴 것)
    settled: Vec<(u64, WorldShape)>,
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
            settled: self.settled.clone(),
            passing: self.passing.clone(),
            steps: self.steps,
        }
    }

    /// 저장한 내부 상태로 되돌린다.
    pub fn restore_state(&mut self, state: &PhysicsState) {
        self.bodies.clone_from(&state.bodies);
        self.contacts.clone_from(&state.contacts);
        self.solver.restore_contacts(&state.solver);
        self.settled.clone_from(&state.settled);
        self.passing.clone_from(&state.passing);
        self.steps = state.steps;
    }

    /// 지금 닿아 있는 쌍 전체 (엔티티 번호순).
    #[must_use]
    pub fn contacts(&self) -> &[Collision] {
        &self.contacts
    }

    /// `entity`와 지금 닿아 있는 상대들.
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

    /// 마지막 틱의 넓은 단계 후보 쌍 수.
    #[must_use]
    pub fn candidate_pairs(&self) -> usize {
        self.pairs.len()
    }

    /// 깨어 있는 동적 강체 수.
    #[must_use]
    pub fn awake_bodies(&self) -> usize {
        self.solver.awake_count()
    }

    /// 마지막 틱에 강체 계산이 푼 접촉 수.
    #[must_use]
    pub fn solved_contacts(&self) -> usize {
        self.solver.contact_count()
    }

    /// 광선을 쏴서 가장 가까운 물체 (`mask`와 겹치는 레이어만, 센서도 맞는다).
    #[must_use]
    pub fn raycast(
        &self,
        origin: DVec2,
        dir: DVec2,
        max: f64,
        mask: u32,
    ) -> Option<(Entity, RayHit)> {
        self.raycast_filtered(origin, dir, max, &RayFilter::mask(mask))
    }

    /// 거르기 조건으로 광선을 쏜다 (자기 자신 빼기·센서 빼기).
    #[must_use]
    pub fn raycast_filtered(
        &self,
        origin: DVec2,
        dir: DVec2,
        max: f64,
        filter: &RayFilter,
    ) -> Option<(Entity, RayHit)> {
        let length = dir.length();
        if length <= 1e-12 {
            return None;
        }
        let dir = dir / length;
        let mut best: Option<(Entity, RayHit)> = None;
        for body in &self.bodies {
            if body.layers & filter.mask == 0
                || (body.sensor && !filter.sensors)
                || filter.exclude == Some(body.entity)
            {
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
                one_way: collider.one_way,
            });
        }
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
        self.nested.clear();
        self.carried.clear();
        for body in &self.bodies {
            let nested = world.parent(body.entity).is_some();
            self.nested.push(nested);
            self.carried
                .push(nested.then(|| carrier_moving(world, body.entity)).flatten());
        }
        self.find_disturbed(world);
    }

    /// 잠든 이웃을 깨울 물체를 고른다.
    fn find_disturbed(&mut self, world: &World) {
        self.disturbed.clear();
        let mut previous = self.settled.iter().peekable();
        for (body, carried) in self.bodies.iter().zip(&self.carried) {
            let key = body.entity.to_bits();
            while previous.next_if(|(k, _)| *k < key).is_some() {}
            let moved = previous
                .next_if(|(k, _)| *k == key)
                .is_none_or(|(_, shape)| *shape != body.shape);
            let kinematic_moving = world
                .get::<RigidBody>(body.entity)
                .is_some_and(|r| r.kind == BodyKind::Kinematic)
                && world
                    .get::<Velocity>(body.entity)
                    .is_some_and(|v| v.linear != DVec2::ZERO || v.angular != 0.0);
            // 강체를 따라가는 자식은 그 강체가 움직일 때만 깨운다 (아니면 잠들자마자 다시 깬다).
            let disturbed = match carried {
                Some(moving) => *moving,
                None => moved || kinematic_moving,
            };
            self.disturbed.push(disturbed);
        }
    }

    /// 틱이 끝난 뒤의 도형을 기억한다.
    fn settle(&mut self, world: &World) {
        self.settled.clear();
        for (body, m) in self.bodies.iter().zip(&self.solver.motions) {
            let mut shape = body.shape;
            if m.kind.is_some()
                && let (Some(collider), Some(t)) = (
                    world.get::<Collider>(body.entity),
                    world.get::<Transform>(body.entity),
                )
            {
                shape = collider.world_shape(t.translation, t.rotation, t.scale);
            }
            self.settled.push((body.entity.to_bits(), shape));
        }
    }

    /// 물체 `i`·`j` 중 하나가 다른 하나의 조상인지.
    fn related(&self, world: &World, i: usize, j: usize) -> bool {
        let (Some(a), Some(b)) = (self.bodies.get(i), self.bodies.get(j)) else {
            return false;
        };
        (self.nested.get(i) == Some(&true) && is_ancestor(world, b.entity, a.entity))
            || (self.nested.get(j) == Some(&true) && is_ancestor(world, a.entity, b.entity))
    }

    /// 겹침 판정 → 이번 접촉 목록과 이벤트.
    fn detect(&mut self, world: &World, cell_size: f64, events: &mut CollisionEvents) {
        self.aabbs.clear();
        self.aabbs
            .extend(self.bodies.iter().map(|b| b.shape.aabb()));
        self.fixed.clear();
        self.fixed.extend(self.bodies.iter().map(|b| {
            world
                .get::<RigidBody>(b.entity)
                .is_some_and(|r| r.kind == BodyKind::Static)
        }));
        self.grid
            .pairs(&self.aabbs, &self.fixed, cell_size, &mut self.pairs);
        std::mem::swap(&mut self.previous, &mut self.contacts);
        self.contacts.clear();
        self.manifolds.clear();
        let mut lost = Vec::new();
        self.passing_next.clear();
        for &(i, j) in &self.pairs {
            let (Some(a), Some(b)) = (self.bodies.get(i as usize), self.bodies.get(j as usize))
            else {
                continue;
            };
            if a.layers & b.mask == 0 || b.layers & a.mask == 0 {
                continue;
            }
            if self.related(world, i as usize, j as usize) {
                continue;
            }
            if let Some(manifold) = geometry::collide(&a.shape, &b.shape) {
                if a.one_way != b.one_way && !a.sensor && !b.sensor {
                    let key = (a.entity.to_bits(), b.entity.to_bits());
                    let blocks = if a.one_way {
                        one_way_blocks(a, manifold.normal)
                    } else {
                        one_way_blocks(b, -manifold.normal)
                    };
                    if !blocks || self.passing.binary_search(&key).is_ok() {
                        self.passing_next.push(key);
                        continue;
                    }
                }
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
                    if !p.sensor {
                        lost.push((p.a, p.b));
                    }
                    o += 1;
                }
                (None, None) => break,
            }
        }
        self.passing_next.sort_unstable();
        std::mem::swap(&mut self.passing, &mut self.passing_next);
        self.wake_lost(&lost);
        self.steps += 1;
    }

    /// 상대가 사라졌거나 밖에서 옮겨져 끊긴 접촉 쌍의 남은 쪽을 깨운다 (그냥 떨어진 쌍은 깨우지 않는다).
    fn wake_lost(&mut self, lost: &[(Entity, Entity)]) {
        let index = |bodies: &[Body], e: Entity| {
            bodies
                .binary_search_by_key(&e.to_bits(), |b| b.entity.to_bits())
                .ok()
        };
        let mut wake = Vec::new();
        for &(a, b) in lost {
            for (stay, other) in [(a, b), (b, a)] {
                let Some(k) = index(&self.bodies, stay) else {
                    continue;
                };
                let gone_or_moved =
                    index(&self.bodies, other).is_none_or(|j| self.disturbed.get(j) == Some(&true));
                if gone_or_moved {
                    wake.push(k);
                }
            }
        }
        for k in wake {
            if let Some(d) = self.disturbed.get_mut(k) {
                *d = true;
            }
        }
    }
}

fn is_ancestor(world: &World, ancestor: Entity, entity: Entity) -> bool {
    let mut cursor = world.parent(entity);
    for _ in 0..=world.entity_count() {
        match cursor {
            Some(e) if e == ancestor => return true,
            Some(e) => cursor = world.parent(e),
            None => return false,
        }
    }
    false
}

/// 자식 콜라이더가 따라가는 가장 가까운 강체 조상이 움직이는 중인지.
fn carrier_moving(world: &World, entity: Entity) -> Option<bool> {
    let mut cursor = world.parent(entity);
    for _ in 0..=world.entity_count() {
        let e = cursor?;
        if let Some(rigid) = world.get::<RigidBody>(e) {
            if rigid.kind == BodyKind::Static {
                return None;
            }
            let asleep = world.get::<SleepState>(e).is_some_and(|s| s.asleep);
            let moving = world
                .get::<Velocity>(e)
                .is_some_and(|v| v.linear != DVec2::ZERO || v.angular != 0.0);
            return Some(moving && !asleep);
        }
        cursor = world.parent(e);
    }
    None
}

/// `FixedUpdate`: 겹침을 판정해 이벤트를 쌓고 강체를 한 틱 움직인다.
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
    physics.detect(world, settings.cell_size, &mut events);
    let PhysicsWorld {
        bodies,
        manifolds,
        disturbed,
        solver,
        ..
    } = &mut physics;
    solver.gather(world, bodies);
    let index_of = |e: Entity| {
        bodies
            .binary_search_by_key(&e.to_bits(), |b| b.entity.to_bits())
            .ok()
    };
    solver.joints = joints::gather(world, &index_of, &solver.motions);
    solver.step(dt, &settings.solver, manifolds, disturbed);
    sweep_bullets(&mut solver.motions, bodies);
    solver.write_back(world, bodies);
    for j in &solver.joints {
        if let Some(joint) = world.get_mut::<Joint2d>(j.entity) {
            joint.cache.error = j.error;
        }
    }
    physics.settle(world);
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

/// 빠른 물체(`bullet`)의 이번 틱 이동을 몸 두께의 절반씩 나눠, 처음 겹친 자리에서 멈춘다 (다음 틱 접촉이 튕긴다).
fn sweep_bullets(motions: &mut [dynamics::Motion], bodies: &[Body]) {
    for i in 0..motions.len().min(bodies.len()) {
        let m = motions[i];
        if !(m.bullet && m.dynamic() && m.awake) {
            continue;
        }
        let delta = m.position - m.start;
        let shape = bodies[i].shape;
        let step = (shape.thinnest() * 0.5).max(0.5);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "1~256 나눔"
        )]
        let parts = (delta.length() / step).ceil().clamp(1.0, 256.0) as u32;
        if parts <= 1 {
            continue;
        }
        let me = &bodies[i];
        'search: for k in 1..=parts {
            let at = delta * (f64::from(k) / f64::from(parts));
            let moved = shape.translated(at);
            for (j, other) in bodies.iter().enumerate() {
                if j == i
                    || other.sensor
                    || me.sensor
                    || other.layers & me.mask == 0
                    || me.layers & other.mask == 0
                {
                    continue;
                }
                if moved.aabb().overlaps(&other.shape.aabb())
                    && geometry::collide(&moved, &other.shape).is_some_and(|c| c.depth() > 0.0)
                {
                    motions[i].position = m.start + at;
                    break 'search;
                }
            }
        }
    }
}

fn clear_events(mut events: ResMut<CollisionEvents>) {
    events.started.clear();
    events.ended.clear();
}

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
            WorldShape::Capsule { a, b, radius } => {
                draw.circle(a, radius, color);
                draw.circle(b, radius, color);
                let side = (b - a).normalize_or(DVec2::Y).perp() * radius;
                draw.line(a + side, b + side, color);
                draw.line(a - side, b - side, color);
            }
            WorldShape::Box { .. } => {
                if let Some(corners) = body.shape.corners() {
                    for i in 0..4 {
                        draw.line(corners[i], corners[(i + 1) % 4], color);
                    }
                }
            }
            WorldShape::Polygon { poly } => {
                let v = poly.vertices();
                for i in 0..v.len() {
                    draw.line(v[i], v[(i + 1) % v.len()], color);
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
