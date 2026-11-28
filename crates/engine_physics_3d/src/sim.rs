//! rapier3d 상태와 ECS 사이의 동기화, 접촉 목록·이벤트, 질의, 되감기 상태.
//!
//! 고정 틱 한 번:
//! 1. **들여오기** — 콜라이더가 있는 엔티티를 번호순으로 훑어, 새것은 rapier에 넣고, 모양·종류·재질이 바뀐 것은
//!    다시 만들고, 게임·AI가 `Transform`·`Velocity3d`를 바꾼 것은 그 값으로 옮긴다. 사라진 엔티티는 뺀다.
//! 2. rapier 한 틱.
//! 3. **내보내기** — 동적·키네마틱 강체의 위치·회전·속도를 컴포넌트에 쓴다. 쓴 값을 기억해 두고
//!    다음 틱에 컴포넌트가 그 값과 다르면 "밖에서 바꿨다"로 본다.
//! 4. 접촉 목록을 엔티티 번호순으로 만들고 직전 목록과 비교해 `started`/`ended` 이벤트를 낸다 (2D와 같은 방식).

use std::collections::BTreeMap;

use engine_ecs::{ChildOf, Entity, World};
use engine_graphics::{Color, DebugDraw};
use engine_transform::{GlobalTransform, Transform};
use glam::{DVec3, Quat, Vec3};
use rapier3d::prelude as rp;

use crate::{
    BodyKind3d, Collider3d, Collision3d, CollisionEvents3d, PhysicsMaterial3d, PhysicsSettings3d,
    RigidBody3d, Shape3d, Velocity3d,
};

type RVec = rapier3d::math::Vector;
type RQuat = rapier3d::math::Rotation;

fn to_r(v: Vec3) -> RVec {
    RVec::new(v.x, v.y, v.z)
}

fn from_r(v: RVec) -> Vec3 {
    Vec3::new(v.x, v.y, v.z)
}

fn quat_to_r(q: Quat) -> RQuat {
    RQuat::from_xyzw(q.x, q.y, q.z, q.w)
}

fn quat_from_r(q: RQuat) -> Quat {
    Quat::from_xyzw(q.x, q.y, q.z, q.w)
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "rapier는 f32 (계획 §2: 원점에서 수 km 안은 충분)"
)]
fn pose(translation: DVec3, rotation: Quat) -> rapier3d::math::Pose {
    rapier3d::math::Pose::from_parts(
        RVec::new(
            translation.x as f32,
            translation.y as f32,
            translation.z as f32,
        ),
        quat_to_r(rotation),
    )
}

fn entity_of(user_data: u128) -> Entity {
    let bits = u64::try_from(user_data).unwrap_or(0);
    Entity::from_raw(
        u32::try_from(bits & 0xffff_ffff).unwrap_or(0),
        u32::try_from(bits >> 32).unwrap_or(0),
    )
}

/// 바뀌면 rapier 물체를 다시 만드는 설정 묶음.
#[derive(Debug, Clone, PartialEq)]
struct Desc {
    collider: Collider3d,
    body: Option<RigidBody3d>,
    material: PhysicsMaterial3d,
    scale: Vec3,
    child: bool,
}

/// 자식 콜라이더가 한 틱에 이보다 멀리(m) 옮겨지면 순간 이동으로 본다 (60 m/s @ 60 Hz).
/// 키네마틱 목표 위치로 옮기면 rapier가 그 거리를 한 틱의 속도로 바꿔 이웃을 튕겨 내므로, 바로 놓는다.
const TELEPORT_DISTANCE: f64 = 1.0;
/// 한 틱에 이보다 크게(라디안) 돌면 순간 이동으로 본다.
const TELEPORT_ANGLE: f32 = 0.5;

/// 부모-자식 쌍을 거르는 rapier 훅: 엔티티가 상대의 조상이면 접촉도 겹침도 만들지 않는다.
/// 훅 플래그는 자식 콜라이더에만 켠다 (쌍 중 한쪽만 켜져 있어도 불린다).
struct FamilyFilter<'a> {
    /// 자식 엔티티 → 조상 엔티티들 (번호 비트)
    ancestors: &'a BTreeMap<u64, Vec<u64>>,
}

impl FamilyFilter<'_> {
    fn related(&self, context: &rp::PairFilterContext) -> bool {
        let entity = |h| {
            context
                .colliders
                .get(h)
                .map(|c: &rp::Collider| entity_of(c.user_data).to_bits())
        };
        let (Some(a), Some(b)) = (entity(context.collider1), entity(context.collider2)) else {
            return false;
        };
        let has = |child: u64, ancestor: u64| {
            self.ancestors
                .get(&child)
                .is_some_and(|list| list.contains(&ancestor))
        };
        has(a, b) || has(b, a)
    }
}

impl rp::PhysicsHooks for FamilyFilter<'_> {
    fn filter_contact_pair(&self, context: &rp::PairFilterContext) -> Option<rp::SolverFlags> {
        (!self.related(context)).then(rp::SolverFlags::default)
    }

    fn filter_intersection_pair(&self, context: &rp::PairFilterContext) -> bool {
        !self.related(context)
    }
}

/// 조상 엔티티들 (가까운 순, 걸음 수를 엔티티 수로 제한).
fn ancestors_of(world: &World, entity: Entity) -> Vec<u64> {
    let mut out = Vec::new();
    let mut cursor = world.parent(entity);
    while let Some(e) = cursor {
        if out.len() > world.entity_count() {
            break;
        }
        out.push(e.to_bits());
        cursor = world.parent(e);
    }
    out
}

/// rapier에 들어간 엔티티 하나.
#[derive(Debug, Clone)]
struct Tracked {
    entity: Entity,
    body: rp::RigidBodyHandle,
    collider: rp::ColliderHandle,
    desc: Desc,
    /// 마지막으로 보고 쓴 위치·회전 (컴포넌트가 이것과 다르면 밖에서 옮긴 것)
    translation: DVec3,
    rotation: Quat,
    /// 마지막으로 쓴 속도
    velocity: Velocity3d,
}

impl Tracked {
    fn kind(&self) -> BodyKind3d {
        if self.desc.child {
            return BodyKind3d::Kinematic;
        }
        self.desc
            .body
            .as_ref()
            .map_or(BodyKind3d::Static, |b| b.kind)
    }
}

/// 디버그 선으로 그릴 콜라이더 하나 (월드 좌표).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WireShape {
    /// 엔티티
    pub entity: Entity,
    /// 모양 (스케일 적용 후)
    pub shape: Shape3d,
    /// 가운데 (오프셋 포함)
    pub center: DVec3,
    /// 회전
    pub rotation: Quat,
    /// 센서인지
    pub sensor: bool,
    /// 잠든 강체인지
    pub sleeping: bool,
}

/// 광선이 맞은 곳.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RayHit3d {
    /// 맞은 엔티티
    pub entity: Entity,
    /// 출발점에서의 거리 (m)
    pub distance: f32,
    /// 맞은 점 (월드)
    pub point: DVec3,
    /// 표면 법선
    pub normal: Vec3,
}

/// 되감기용 물리 내부 상태: rapier의 물체·콜라이더·섬·넓은/좁은 단계 + 엔티티 연결 + 접촉 목록.
/// 월드 컴포넌트는 `engine_scene::capture_state`가 따로 저장한다 (M7과 같은 사용법).
#[derive(Clone, Default)]
pub struct PhysicsState3d {
    islands: rp::IslandManager,
    broad_phase: rp::BroadPhaseBvh,
    narrow_phase: rp::NarrowPhase,
    bodies: rp::RigidBodySet,
    colliders: rp::ColliderSet,
    impulse_joints: rp::ImpulseJointSet,
    multibody_joints: rp::MultibodyJointSet,
    soft_bodies: rp::SoftBodySet,
    tracked: BTreeMap<u64, Tracked>,
    contacts: Vec<Collision3d>,
    steps: u64,
}

impl std::fmt::Debug for PhysicsState3d {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PhysicsState3d")
            .field("bodies", &self.tracked.len())
            .field("steps", &self.steps)
            .finish_non_exhaustive()
    }
}

/// 3D 물리 상태 리소스: rapier 월드, 엔티티 ↔ 핸들, 마지막 틱의 접촉 목록과 질의 함수.
#[derive(Default)]
pub struct PhysicsWorld3d {
    rapier: rp::PhysicsWorld,
    tracked: BTreeMap<u64, Tracked>,
    contacts: Vec<Collision3d>,
    previous: Vec<Collision3d>,
    /// 이번 틱 직전 속도 (부딪힌 속도 계산)
    before: BTreeMap<u64, Vec3>,
    /// 자식 콜라이더 엔티티 → 조상들 (부모-자식 쌍 거르기, 틱마다 다시 만든다)
    ancestors: BTreeMap<u64, Vec<u64>>,
    steps: u64,
}

impl std::fmt::Debug for PhysicsWorld3d {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PhysicsWorld3d")
            .field("bodies", &self.tracked.len())
            .field("contacts", &self.contacts.len())
            .field("steps", &self.steps)
            .finish_non_exhaustive()
    }
}

/// 엔티티 하나를 들여올 때 쓰는 값.
struct Input {
    entity: Entity,
    desc: Desc,
    translation: DVec3,
    rotation: Quat,
    velocity: Option<Velocity3d>,
}

fn shape_of(shape: Shape3d, scale: Vec3) -> rp::SharedShape {
    let s = scale.abs();
    let wide = s.x.max(s.z);
    match shape {
        Shape3d::Ball { radius } => rp::SharedShape::ball(radius * s.max_element()),
        Shape3d::Cuboid { half } => {
            let h = half * s;
            rp::SharedShape::cuboid(h.x, h.y, h.z)
        }
        Shape3d::Capsule {
            half_height,
            radius,
        } => rp::SharedShape::capsule_y(half_height * s.y, radius * wide),
        Shape3d::Cylinder {
            half_height,
            radius,
        } => rp::SharedShape::cylinder(half_height * s.y, radius * wide),
    }
}

fn scaled(shape: Shape3d, scale: Vec3) -> Shape3d {
    let s = scale.abs();
    let wide = s.x.max(s.z);
    match shape {
        Shape3d::Ball { radius } => Shape3d::Ball {
            radius: radius * s.max_element(),
        },
        Shape3d::Cuboid { half } => Shape3d::Cuboid { half: half * s },
        Shape3d::Capsule {
            half_height,
            radius,
        } => Shape3d::Capsule {
            half_height: half_height * s.y,
            radius: radius * wide,
        },
        Shape3d::Cylinder {
            half_height,
            radius,
        } => Shape3d::Cylinder {
            half_height: half_height * s.y,
            radius: radius * wide,
        },
    }
}

impl PhysicsWorld3d {
    /// 되감기용 내부 상태를 저장한다.
    #[must_use]
    pub fn save_state(&self) -> PhysicsState3d {
        let r = &self.rapier;
        PhysicsState3d {
            islands: r.islands.clone(),
            broad_phase: r.broad_phase.clone(),
            narrow_phase: r.narrow_phase.clone(),
            bodies: r.bodies.clone(),
            colliders: r.colliders.clone(),
            impulse_joints: r.impulse_joints.clone(),
            multibody_joints: r.multibody_joints.clone(),
            soft_bodies: r.soft_bodies.clone(),
            tracked: self.tracked.clone(),
            contacts: self.contacts.clone(),
            steps: self.steps,
        }
    }

    /// 저장한 내부 상태로 되돌린다 (월드 컴포넌트는 `engine_scene::restore_state`로 함께 되돌린다).
    pub fn restore_state(&mut self, state: &PhysicsState3d) {
        let r = &mut self.rapier;
        r.islands.clone_from(&state.islands);
        r.broad_phase.clone_from(&state.broad_phase);
        r.narrow_phase.clone_from(&state.narrow_phase);
        r.bodies.clone_from(&state.bodies);
        r.colliders.clone_from(&state.colliders);
        r.impulse_joints.clone_from(&state.impulse_joints);
        r.multibody_joints.clone_from(&state.multibody_joints);
        r.soft_bodies.clone_from(&state.soft_bodies);
        // 작업 공간 (상태가 아님): 새로 만든다
        r.physics_pipeline = rp::PhysicsPipeline::new();
        r.ccd_solver = rp::CCDSolver::new();
        self.tracked.clone_from(&state.tracked);
        self.contacts.clone_from(&state.contacts);
        self.previous.clear();
        self.steps = state.steps;
    }

    /// 지금 닿아 있는 쌍 전체 (엔티티 번호순).
    #[must_use]
    pub fn contacts(&self) -> &[Collision3d] {
        &self.contacts
    }

    /// `entity`와 지금 닿아 있는 상대들 (`GetOverlappingActors`).
    pub fn touching(&self, entity: Entity) -> impl Iterator<Item = (Entity, &Collision3d)> + '_ {
        self.contacts
            .iter()
            .filter_map(move |c| c.other(entity).map(|o| (o, c)))
    }

    /// 물리에 들어간 엔티티 수.
    #[must_use]
    pub fn body_count(&self) -> usize {
        self.tracked.len()
    }

    /// 깨어 있는 동적 강체 수 (통계).
    #[must_use]
    pub fn awake_bodies(&self) -> usize {
        self.tracked
            .values()
            .filter(|t| {
                t.kind() == BodyKind3d::Dynamic
                    && self
                        .rapier
                        .bodies
                        .get(t.body)
                        .is_some_and(|b| !b.is_sleeping())
            })
            .count()
    }

    /// 지금까지 돈 물리 틱 수.
    #[must_use]
    pub fn steps(&self) -> u64 {
        self.steps
    }

    /// 엔티티가 물리에 들어가 있는지와 종류.
    #[must_use]
    pub fn kind_of(&self, entity: Entity) -> Option<BodyKind3d> {
        self.tracked.get(&entity.to_bits()).map(Tracked::kind)
    }

    /// 엔티티의 강체가 잠들었는지.
    #[must_use]
    pub fn is_sleeping(&self, entity: Entity) -> bool {
        self.tracked
            .get(&entity.to_bits())
            .and_then(|t| self.rapier.bodies.get(t.body))
            .is_some_and(rp::RigidBody::is_sleeping)
    }

    /// 엔티티의 질량 (kg). 정적이면 0.
    #[must_use]
    pub fn mass(&self, entity: Entity) -> f32 {
        self.tracked
            .get(&entity.to_bits())
            .and_then(|t| self.rapier.bodies.get(t.body))
            .map_or(0.0, rp::RigidBody::mass)
    }

    fn filter(mask: u32) -> rp::QueryFilter<'static> {
        rp::QueryFilter::default().groups(rp::InteractionGroups::new(
            rp::Group::ALL,
            rp::Group::from_bits_truncate(mask),
            rp::InteractionTestMode::And,
        ))
    }

    /// 광선을 쏴서 가장 가까운 물체 (`LineTraceByChannel`). 마지막 물리 틱 기준, 센서도 맞는다.
    #[must_use]
    #[expect(clippy::cast_possible_truncation, reason = "rapier는 f32 (계획 §2)")]
    pub fn raycast(&self, origin: DVec3, dir: Vec3, max: f32, mask: u32) -> Option<RayHit3d> {
        let dir = dir.try_normalize()?;
        let ray = rp::Ray::new(
            RVec::new(origin.x as f32, origin.y as f32, origin.z as f32),
            to_r(dir),
        );
        let (handle, hit) =
            self.rapier
                .cast_ray_and_get_normal(&ray, max, true, Self::filter(mask))?;
        let collider = self.rapier.colliders.get(handle)?;
        Some(RayHit3d {
            entity: entity_of(collider.user_data),
            distance: hit.time_of_impact,
            point: origin + (dir * hit.time_of_impact).as_dvec3(),
            normal: from_r(hit.normal),
        })
    }

    /// 구와 겹치는 물체들 (엔티티 번호순, `OverlapMultiByChannel`). 마지막 물리 틱 기준.
    #[must_use]
    pub fn overlap_sphere(&self, center: DVec3, radius: f32, mask: u32) -> Vec<Entity> {
        let ball = rp::Ball::new(radius);
        let mut found: Vec<Entity> = self
            .rapier
            .intersect_shape(pose(center, Quat::IDENTITY), &ball, Self::filter(mask))
            .map(|(_, c)| entity_of(c.user_data))
            .collect();
        found.sort_by_key(|e| e.to_bits());
        found.dedup();
        found
    }

    /// 디버그 선용 콜라이더 목록 (엔티티 번호순, 마지막 틱 위치).
    #[must_use]
    pub fn wires(&self) -> Vec<WireShape> {
        self.tracked
            .values()
            .filter_map(|t| {
                let collider = self.rapier.colliders.get(t.collider)?;
                let at = collider.position();
                let body = self.rapier.bodies.get(t.body);
                Some(WireShape {
                    entity: t.entity,
                    shape: scaled(t.desc.collider.shape, t.desc.scale),
                    center: from_r(at.translation).as_dvec3(),
                    rotation: quat_from_r(at.rotation),
                    sensor: t.desc.collider.sensor,
                    sleeping: t.kind() == BodyKind3d::Dynamic
                        && body.is_some_and(rp::RigidBody::is_sleeping),
                })
            })
            .collect()
    }

    /// 월드에서 콜라이더가 있는 엔티티를 번호순으로 모은다. 자식의 조상 목록도 다시 만든다.
    fn gather(&mut self, world: &mut World) -> Vec<Input> {
        let mut found: Vec<(Entity, Collider3d, Transform)> = world
            .query::<(Entity, &Collider3d, &Transform)>()
            .map(|(e, c, t)| (e, c.clone(), *t))
            .collect();
        found.sort_by_key(|(e, ..)| e.to_bits());
        self.ancestors.clear();
        found
            .into_iter()
            .map(|(entity, collider, transform)| {
                let child = world.get::<ChildOf>(entity).is_some();
                if child {
                    self.ancestors
                        .insert(entity.to_bits(), ancestors_of(world, entity));
                }
                // 자식은 부모를 따라간다: 직전 프레임의 전역 트랜스폼
                let (translation, rotation, scale) = match world.get::<GlobalTransform>(entity) {
                    Some(g) if child => (g.translation, g.rotation, g.scale),
                    _ => (transform.translation, transform.rotation, transform.scale),
                };
                Input {
                    entity,
                    desc: Desc {
                        collider,
                        body: world.get::<RigidBody3d>(entity).cloned(),
                        material: world
                            .get::<PhysicsMaterial3d>(entity)
                            .copied()
                            .unwrap_or_default(),
                        scale,
                        child,
                    },
                    translation,
                    rotation,
                    velocity: world.get::<Velocity3d>(entity).copied(),
                }
            })
            .collect()
    }

    fn insert(&mut self, input: &Input) -> Tracked {
        let desc = &input.desc;
        let builder = if desc.child {
            rp::RigidBodyBuilder::kinematic_position_based()
        } else {
            match desc.body.as_ref().map(|b| b.kind) {
                Some(BodyKind3d::Dynamic) => rp::RigidBodyBuilder::dynamic(),
                Some(BodyKind3d::Kinematic) => rp::RigidBodyBuilder::kinematic_velocity_based(),
                Some(BodyKind3d::Static) | None => rp::RigidBodyBuilder::fixed(),
            }
        };
        let velocity = input.velocity.unwrap_or_default();
        let mut builder = builder
            .pose(pose(input.translation, input.rotation))
            .linvel(to_r(velocity.linear))
            .angvel(to_r(velocity.angular))
            .user_data(u128::from(input.entity.to_bits()));
        if let Some(body) = &desc.body {
            builder = builder
                .gravity_scale(body.gravity_scale)
                .linear_damping(body.linear_damping)
                .angular_damping(body.angular_damping)
                .ccd_enabled(body.ccd);
            if body.lock_rotation {
                builder = builder.lock_rotations();
            }
        }
        let body = self.rapier.bodies.insert(builder);
        let c = &desc.collider;
        let mut collider = rp::ColliderBuilder::new(shape_of(c.shape, desc.scale))
            .translation(to_r(c.offset * desc.scale))
            .sensor(c.sensor)
            .density(desc.material.density)
            .friction(desc.material.friction)
            .restitution(desc.material.restitution)
            .collision_groups(rp::InteractionGroups::new(
                rp::Group::from_bits_truncate(c.layers),
                rp::Group::from_bits_truncate(c.mask),
                rp::InteractionTestMode::And,
            ))
            .user_data(u128::from(input.entity.to_bits()))
            // 키네마틱·정적끼리도 접촉·겹침을 알린다 (2D와 같다). 해결기는 깨어 있는 동적 강체가 낀
            // 쌍만 풀므로 밀어내는 동작은 그대로다.
            .active_collision_types(rp::ActiveCollisionTypes::all());
        if desc.child {
            // 자기 조상과의 쌍을 거른다 (`FamilyFilter`)
            collider = collider.active_hooks(
                rp::ActiveHooks::FILTER_CONTACT_PAIRS | rp::ActiveHooks::FILTER_INTERSECTION_PAIR,
            );
        }
        let collider =
            self.rapier
                .colliders
                .insert_with_parent(collider, body, &mut self.rapier.bodies);
        Tracked {
            entity: input.entity,
            body,
            collider,
            desc: desc.clone(),
            translation: input.translation,
            rotation: input.rotation,
            velocity,
        }
    }

    fn remove(&mut self, tracked: &Tracked) {
        let r = &mut self.rapier;
        r.bodies.remove(
            tracked.body,
            &mut r.islands,
            &mut r.colliders,
            &mut r.impulse_joints,
            &mut r.multibody_joints,
            &mut r.soft_bodies,
            true,
        );
    }

    /// 1단계: 월드 → rapier.
    fn sync_in(&mut self, world: &mut World) {
        let inputs = self.gather(world);
        let live: std::collections::BTreeSet<u64> =
            inputs.iter().map(|i| i.entity.to_bits()).collect();
        let gone: Vec<u64> = self
            .tracked
            .keys()
            .filter(|k| !live.contains(k))
            .copied()
            .collect();
        for key in gone {
            if let Some(tracked) = self.tracked.remove(&key) {
                self.remove(&tracked);
            }
        }
        for input in &inputs {
            let key = input.entity.to_bits();
            let rebuild = self.tracked.get(&key).map(|t| t.desc != input.desc);
            match rebuild {
                None => {
                    let tracked = self.insert(input);
                    self.tracked.insert(key, tracked);
                }
                Some(true) => {
                    if let Some(old) = self.tracked.remove(&key) {
                        self.remove(&old);
                    }
                    let tracked = self.insert(input);
                    self.tracked.insert(key, tracked);
                }
                Some(false) => self.update(key, input),
            }
        }
        self.before.clear();
        for (key, tracked) in &self.tracked {
            if let Some(body) = self.rapier.bodies.get(tracked.body) {
                self.before.insert(*key, from_r(body.linvel()));
            }
        }
    }

    /// 이미 있는 물체: 밖에서 옮겼거나 속도를 바꿨으면 반영한다.
    fn update(&mut self, key: u64, input: &Input) {
        let Some(tracked) = self.tracked.get_mut(&key) else {
            return;
        };
        let Some(body) = self.rapier.bodies.get_mut(tracked.body) else {
            return;
        };
        let moved = input.translation != tracked.translation || input.rotation != tracked.rotation;
        if tracked.desc.child {
            let jump = (input.translation - tracked.translation).length() > TELEPORT_DISTANCE
                || input.rotation.angle_between(tracked.rotation) > TELEPORT_ANGLE;
            if moved && jump {
                // 순간 이동: 속도 없이 바로 놓는다 (이웃이 튕겨 나가지 않게)
                body.set_position(pose(input.translation, input.rotation), true);
            } else if moved {
                body.set_next_kinematic_position(pose(input.translation, input.rotation));
            }
        } else if moved {
            body.set_position(pose(input.translation, input.rotation), true);
        }
        tracked.translation = input.translation;
        tracked.rotation = input.rotation;
        if let Some(velocity) = input.velocity {
            let kinematic = tracked.kind() == BodyKind3d::Kinematic && !tracked.desc.child;
            if kinematic || velocity != tracked.velocity {
                body.set_linvel(to_r(velocity.linear), true);
                body.set_angvel(to_r(velocity.angular), true);
                tracked.velocity = velocity;
            }
        }
    }

    /// 3단계: rapier → 월드 (동적·키네마틱, 자식 제외).
    fn sync_out(&mut self, world: &mut World) {
        for tracked in self.tracked.values_mut() {
            if tracked.desc.child || tracked.kind() == BodyKind3d::Static {
                continue;
            }
            let Some(body) = self.rapier.bodies.get(tracked.body) else {
                continue;
            };
            let translation = from_r(body.translation()).as_dvec3();
            let rotation = quat_from_r(*body.rotation());
            let velocity = Velocity3d {
                linear: from_r(body.linvel()),
                angular: from_r(body.angvel()),
            };
            if let Some(transform) = world.get_mut::<Transform>(tracked.entity) {
                transform.translation = translation;
                transform.rotation = rotation;
            }
            if let Some(v) = world.get_mut::<Velocity3d>(tracked.entity) {
                *v = velocity;
            } else {
                world.insert(tracked.entity, velocity);
            }
            tracked.translation = translation;
            tracked.rotation = rotation;
            tracked.velocity = velocity;
        }
    }

    /// 4단계: 접촉 목록 → 이벤트.
    fn detect(&mut self, events: &mut CollisionEvents3d) {
        std::mem::swap(&mut self.previous, &mut self.contacts);
        self.contacts.clear();
        let colliders = &self.rapier.colliders;
        let narrow = &self.rapier.narrow_phase;
        for pair in narrow.contact_pairs() {
            if !pair.has_any_active_contact() {
                continue;
            }
            let (Some(c1), Some(c2)) =
                (colliders.get(pair.collider1), colliders.get(pair.collider2))
            else {
                continue;
            };
            let (mut normal, mut point, mut depth) = (Vec3::ZERO, DVec3::ZERO, 0.0);
            if let Some((manifold, contact)) = pair.find_deepest_contact() {
                normal = from_r(manifold.data.normal);
                point = from_r(c1.position() * contact.local_p1).as_dvec3();
                depth = -contact.dist;
            }
            self.contacts.push(Collision3d {
                a: entity_of(c1.user_data),
                b: entity_of(c2.user_data),
                normal,
                point,
                depth,
                sensor: false,
                impact_speed: 0.0,
            });
        }
        for (h1, h2, intersecting) in narrow.intersection_pairs() {
            if !intersecting {
                continue;
            }
            let (Some(c1), Some(c2)) = (colliders.get(h1), colliders.get(h2)) else {
                continue;
            };
            let center = (from_r(c1.translation()) + from_r(c2.translation())) * 0.5;
            self.contacts.push(Collision3d {
                a: entity_of(c1.user_data),
                b: entity_of(c2.user_data),
                normal: Vec3::ZERO,
                point: center.as_dvec3(),
                depth: 0.0,
                sensor: true,
                impact_speed: 0.0,
            });
        }
        for c in &mut self.contacts {
            if c.a.to_bits() > c.b.to_bits() {
                std::mem::swap(&mut c.a, &mut c.b);
                c.normal = -c.normal;
            }
        }
        self.contacts.sort_by_key(Collision3d::key);
        self.contacts.dedup_by_key(|c| c.key());
        // 두 목록 모두 엔티티 번호순 → 한 번 훑어 차이를 낸다
        let (mut n, mut o) = (0, 0);
        while n < self.contacts.len() || o < self.previous.len() {
            let old = self.previous.get(o).copied();
            let Some(new) = self.contacts.get_mut(n) else {
                if let Some(p) = old {
                    events.ended.push((p.a, p.b));
                }
                o += 1;
                continue;
            };
            match old {
                Some(p) if p.key() == new.key() => {
                    new.impact_speed = p.impact_speed;
                    n += 1;
                    o += 1;
                }
                Some(p) if p.key() < new.key() => {
                    events.ended.push((p.a, p.b));
                    o += 1;
                }
                _ => {
                    let va = self
                        .before
                        .get(&new.a.to_bits())
                        .copied()
                        .unwrap_or(Vec3::ZERO);
                    let vb = self
                        .before
                        .get(&new.b.to_bits())
                        .copied()
                        .unwrap_or(Vec3::ZERO);
                    let relative = va - vb;
                    new.impact_speed = if new.sensor {
                        relative.length()
                    } else {
                        relative.dot(new.normal).abs()
                    };
                    events.started.push(*new);
                    n += 1;
                }
            }
        }
        self.steps += 1;
    }
}

/// `FixedUpdate`: 월드 → rapier → 한 틱 → 월드, 접촉 이벤트.
pub fn physics3d_step(world: &mut World) {
    let Some(mut physics) = world.remove_resource::<PhysicsWorld3d>() else {
        return;
    };
    let mut events = world
        .remove_resource::<CollisionEvents3d>()
        .unwrap_or_default();
    let settings = world
        .resource::<PhysicsSettings3d>()
        .cloned()
        .unwrap_or_default();
    let dt = world
        .resource::<engine_time::Time>()
        .map_or(1.0 / 60.0, engine_time::Time::fixed_delta_secs);
    physics.sync_in(world);
    physics.rapier.gravity = to_r(settings.gravity);
    physics.rapier.integration_parameters.dt = dt;
    if let Some(iterations) = std::num::NonZeroUsize::new(settings.solver_iterations as usize) {
        physics.rapier.integration_parameters.num_solver_iterations = iterations.get();
    }
    let PhysicsWorld3d {
        rapier, ancestors, ..
    } = &mut physics;
    rapier.step_with_events(&FamilyFilter { ancestors }, &());
    physics.sync_out(world);
    physics.detect(&mut events);
    world.insert_resource(events);
    world.insert_resource(physics);
}

/// 콜라이더 하나를 선으로 그린다.
pub(crate) fn draw_wire(draw: &mut DebugDraw, wire: &WireShape, color: Color) {
    let up = wire.rotation * Vec3::Y;
    match wire.shape {
        Shape3d::Ball { radius } => {
            for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
                draw.circle3(wire.center, wire.rotation * axis, radius, color);
            }
        }
        Shape3d::Cuboid { half } => draw.box3(wire.center, wire.rotation, half, color),
        Shape3d::Capsule {
            half_height,
            radius,
        }
        | Shape3d::Cylinder {
            half_height,
            radius,
        } => {
            let top = wire.center + (up * half_height).as_dvec3();
            let bottom = wire.center - (up * half_height).as_dvec3();
            draw.circle3(top, up, radius, color);
            draw.circle3(bottom, up, radius, color);
            for side in [Vec3::X, Vec3::Z, -Vec3::X, -Vec3::Z] {
                let offset = (wire.rotation * side * radius).as_dvec3();
                draw.line3(top + offset, bottom + offset, color);
            }
            if matches!(wire.shape, Shape3d::Capsule { .. }) {
                let cap = (up * radius).as_dvec3();
                draw.circle3(top + cap * 0.6, up, radius * 0.8, color);
                draw.circle3(bottom - cap * 0.6, up, radius * 0.8, color);
            }
        }
    }
}
