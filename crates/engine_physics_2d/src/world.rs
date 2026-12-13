//! 물리 월드: 몸체 목록, 넓은 단계 격자, 광선·겹침 질의, 되감기 상태.

use engine_ecs::{ChildOf, Entity, World};
use engine_transform::{GlobalTransform, Transform};
use glam::DVec2;

use crate::broad::Grid;
use crate::collider::Collider;
use crate::dynamics::BodyKind;
use crate::dynamics::RigidBody;
use crate::dynamics::SleepState;
use crate::dynamics::Velocity;
use crate::dynamics::{Solver, SolverContact};
use crate::events::Collision;
use crate::events::CollisionEvents;
use crate::geometry;
use crate::geometry::Aabb;
use crate::geometry::Manifold;
use crate::geometry::RayHit;
use crate::geometry::WorldShape;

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
    /// 이 레이어·마스크와 서로 보는지 (레이어 검사).
    #[must_use]
    pub fn interacts(&self, layers: u32, mask: u32) -> bool {
        self.layers & mask != 0 && layers & self.mask != 0
    }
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
    pub(crate) bodies: Vec<Body>,
    aabbs: Vec<Aabb>,
    fixed: Vec<bool>,
    grid: Grid,
    pairs: Vec<(u32, u32)>,
    contacts: Vec<Collision>,
    previous: Vec<Collision>,
    pub(crate) manifolds: Vec<(usize, usize, Manifold, (u64, u64))>,
    nested: Vec<bool>,
    /// 한쪽 방향 발판을 아래·옆에서 지나는 중인 쌍 (엔티티 번호, 정렬)
    passing: Vec<(u64, u64)>,
    passing_next: Vec<(u64, u64)>,
    pub(crate) disturbed: Vec<bool>,
    carried: Vec<Option<bool>>,
    /// 지난 틱이 끝났을 때의 도형 (다르면 밖에서 옮긴 것)
    settled: Vec<(u64, WorldShape)>,
    pub(crate) solver: Solver,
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

    pub(crate) fn gather(&mut self, world: &mut World) {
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
    pub(crate) fn settle(&mut self, world: &World) {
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
    pub(crate) fn detect(&mut self, world: &World, cell_size: f64, events: &mut CollisionEvents) {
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
            if !a.interacts(b.layers, b.mask) {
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
    world.ancestors(entity).any(|e| e == ancestor)
}

/// 자식 콜라이더가 따라가는 가장 가까운 강체 조상이 움직이는 중인지.
fn carrier_moving(world: &World, entity: Entity) -> Option<bool> {
    let (e, rigid) = world
        .ancestors(entity)
        .find_map(|e| world.get::<RigidBody>(e).map(|rigid| (e, rigid)))?;
    if rigid.kind == BodyKind::Static {
        return None;
    }
    let asleep = world.get::<SleepState>(e).is_some_and(|s| s.asleep);
    let moving = world
        .get::<Velocity>(e)
        .is_some_and(|v| v.linear != DVec2::ZERO || v.angular != 0.0);
    Some(moving && !asleep)
}
