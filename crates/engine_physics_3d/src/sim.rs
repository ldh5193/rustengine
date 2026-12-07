//! rapier3d 상태와 ECS 사이의 동기화, 접촉 이벤트, 질의, 되감기 상태.

use std::collections::BTreeMap;

use crate::{CharacterController3d, CharacterState3d, Joint3d, Joint3dKind};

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

#[derive(Debug, Clone, PartialEq)]
struct Desc {
    collider: Collider3d,
    body: Option<RigidBody3d>,
    material: PhysicsMaterial3d,
    scale: Vec3,
    child: bool,
    character: bool,
}

/// 자식 콜라이더가 한 틱에 이보다 멀리(m) 옮겨지면 순간 이동으로 보고 속도 없이 바로 놓는다.
const TELEPORT_DISTANCE: f64 = 1.0;
const TELEPORT_ANGLE: f32 = 0.5;

/// 부모-자식 쌍을 거르는 rapier 훅 (자식 콜라이더에만 켠다).
struct FamilyFilter<'a> {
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

/// rapier에 넣은 관절과 그때의 설정 (바뀌거나 몸이 다시 만들어지면 다시 넣는다).
#[derive(Debug, Clone)]
struct JointTrack {
    joint: Joint3d,
    bodies: (rp::RigidBodyHandle, rp::RigidBodyHandle),
    handle: rp::ImpulseJointHandle,
}

#[derive(Debug, Clone)]
struct Tracked {
    entity: Entity,
    body: rp::RigidBodyHandle,
    collider: rp::ColliderHandle,
    desc: Desc,
    /// 마지막으로 쓴 위치·회전 (다르면 밖에서 옮긴 것)
    translation: DVec3,
    rotation: Quat,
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
#[derive(Debug, Clone, PartialEq)]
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

/// 되감기용 rapier 내부 상태 (월드 컴포넌트는 `engine_scene::capture_state`가 따로 저장).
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

/// 3D 물리 상태 리소스: rapier 월드, 엔티티 ↔ 핸들, 접촉 목록과 질의.
#[derive(Default)]
pub struct PhysicsWorld3d {
    rapier: rp::PhysicsWorld,
    tracked: BTreeMap<u64, Tracked>,
    joints: BTreeMap<u64, JointTrack>,
    anchor: Option<rp::RigidBodyHandle>,
    contacts: Vec<Collision3d>,
    previous: Vec<Collision3d>,
    before: BTreeMap<u64, Vec3>,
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

struct Input {
    entity: Entity,
    desc: Desc,
    translation: DVec3,
    rotation: Quat,
    velocity: Option<Velocity3d>,
}

fn shape_of(shape: &Shape3d, scale: Vec3) -> rp::SharedShape {
    let s = scale.abs();
    let wide = s.x.max(s.z);
    match shape {
        Shape3d::Ball { radius } => rp::SharedShape::ball(radius * s.max_element()),
        Shape3d::Cuboid { half } => {
            let h = *half * s;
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
        Shape3d::ConvexHull { points } => {
            let points: Vec<RVec> = points.iter().map(|p| to_r(*p * scale)).collect();
            rp::SharedShape::convex_hull(&points).unwrap_or_else(|| rp::SharedShape::ball(0.01))
        }
        Shape3d::HeightField {
            rows,
            cols,
            heights,
            size,
        } => {
            let (nz, nx) = (*rows as usize + 1, *cols as usize + 1);
            if heights.len() != nz * nx || nz < 2 || nx < 2 {
                return rp::SharedShape::ball(0.01);
            }
            let mut data = vec![0.0; nz * nx];
            for z in 0..nz {
                for x in 0..nx {
                    data[z + x * nz] = heights[z * nx + x];
                }
            }
            rp::SharedShape::heightfield(
                rapier3d::parry::utils::Array2::new(nz, nx, data),
                to_r(Vec3::new(size.x * s.x, s.y, size.y * s.z)),
            )
        }
        Shape3d::TriMesh { vertices, indices } => {
            let vertices: Vec<RVec> = vertices.iter().map(|p| to_r(*p * scale)).collect();
            let triangles: Vec<[u32; 3]> = indices
                .as_chunks::<3>()
                .0
                .iter()
                .filter(|t| t.iter().all(|i| (*i as usize) < vertices.len()))
                .copied()
                .collect();
            if triangles.is_empty() {
                return rp::SharedShape::ball(0.01);
            }
            rp::SharedShape::trimesh(vertices, triangles)
                .unwrap_or_else(|_| rp::SharedShape::ball(0.01))
        }
    }
}

fn scaled(shape: &Shape3d, scale: Vec3) -> Shape3d {
    let s = scale.abs();
    let wide = s.x.max(s.z);
    match shape {
        Shape3d::Ball { radius } => Shape3d::Ball {
            radius: radius * s.max_element(),
        },
        Shape3d::Cuboid { half } => Shape3d::Cuboid { half: *half * s },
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
        Shape3d::ConvexHull { points } => Shape3d::ConvexHull {
            points: points.iter().map(|p| *p * scale).collect(),
        },
        Shape3d::TriMesh { vertices, indices } => Shape3d::TriMesh {
            vertices: vertices.iter().map(|p| *p * scale).collect(),
            indices: indices.clone(),
        },
        Shape3d::HeightField { .. } => shape.clone(),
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

    /// 저장한 내부 상태로 되돌린다.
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

    /// `entity`와 지금 닿아 있는 상대들.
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

    /// 깨어 있는 동적 강체 수.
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

    /// 고정 몸 집합의 지문 (고정 콜라이더가 생기거나 사라지면 바뀐다).
    #[must_use]
    pub fn fixed_signature(&self) -> u64 {
        self.tracked
            .values()
            .filter(|t| t.kind() == BodyKind3d::Static)
            .fold(0xcbf2_9ce4_8422_2325, |h, t| {
                (h ^ t.entity.to_bits()).wrapping_mul(0x0100_0000_01b3)
            })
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

    /// 광선을 쏴서 가장 가까운 물체 (센서도 맞는다).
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

    /// 센서와 `except`(그 몸)를 빼고 광선을 쏜다 (카메라·캐릭터 시야).
    #[must_use]
    #[expect(clippy::cast_possible_truncation, reason = "rapier는 f32 (계획 §2)")]
    pub fn raycast_except(
        &self,
        origin: DVec3,
        dir: Vec3,
        max: f32,
        except: Entity,
    ) -> Option<RayHit3d> {
        let dir = dir.try_normalize()?;
        let ray = rp::Ray::new(
            RVec::new(origin.x as f32, origin.y as f32, origin.z as f32),
            to_r(dir),
        );
        let mut filter = rp::QueryFilter::default().exclude_sensors();
        if let Some(t) = self.tracked.get(&except.to_bits()) {
            filter = filter.exclude_rigid_body(t.body);
        }
        let (handle, hit) = self
            .rapier
            .cast_ray_and_get_normal(&ray, max, true, filter)?;
        let collider = self.rapier.colliders.get(handle)?;
        Some(RayHit3d {
            entity: entity_of(collider.user_data),
            distance: hit.time_of_impact,
            point: origin + (dir * hit.time_of_impact).as_dvec3(),
            normal: from_r(hit.normal),
        })
    }

    /// 고정 몸만 맞는 광선 (센서·동적·키네마틱 제외, 안에서 쏘면 빠져나가는 면). 내비메시 굽기용.
    #[must_use]
    #[expect(clippy::cast_possible_truncation, reason = "rapier는 f32 (계획 §2)")]
    pub fn raycast_static(&self, origin: DVec3, dir: Vec3, max: f32) -> Option<RayHit3d> {
        let dir = dir.try_normalize()?;
        let ray = rp::Ray::new(
            RVec::new(origin.x as f32, origin.y as f32, origin.z as f32),
            to_r(dir),
        );
        let filter = rp::QueryFilter::only_fixed().exclude_sensors();
        let (handle, hit) = self
            .rapier
            .cast_ray_and_get_normal(&ray, max, false, filter)?;
        let collider = self.rapier.colliders.get(handle)?;
        Some(RayHit3d {
            entity: entity_of(collider.user_data),
            distance: hit.time_of_impact,
            point: origin + (dir * hit.time_of_impact).as_dvec3(),
            normal: from_r(hit.normal),
        })
    }

    /// 구와 겹치는 물체들 (엔티티 번호순).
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

    /// 디버그 선용 콜라이더 목록.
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
                    shape: scaled(&t.desc.collider.shape, t.desc.scale),
                    center: from_r(at.translation).as_dvec3(),
                    rotation: quat_from_r(at.rotation),
                    sensor: t.desc.collider.sensor,
                    sleeping: t.kind() == BodyKind3d::Dynamic
                        && body.is_some_and(rp::RigidBody::is_sleeping),
                })
            })
            .collect()
    }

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
                        character: world.get::<CharacterController3d>(entity).is_some(),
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
        // 자식 콜라이더는 움직이기 전까지 고정 몸이다 (지형). 옮겨지면 키네마틱으로 바꾼다.
        let builder = if desc.child {
            rp::RigidBodyBuilder::fixed()
        } else if desc.character {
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
        let mut collider = rp::ColliderBuilder::new(shape_of(&c.shape, desc.scale))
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
            // 키네마틱·정적끼리도 접촉을 알린다 (밀어내기는 동적 강체만).
            .active_collision_types(rp::ActiveCollisionTypes::all());
        if desc.child {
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
                body.set_position(pose(input.translation, input.rotation), true);
            } else if moved {
                if body.body_type() == rp::RigidBodyType::Fixed {
                    body.set_body_type(rp::RigidBodyType::KinematicPositionBased, true);
                }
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

    /// `Joint3d`를 rapier 관절로 맞춘다 (새것·바뀐 것·몸이 다시 만들어진 것은 다시 넣는다).
    fn sync_joints(&mut self, world: &mut World) {
        let wanted: Vec<(u64, Joint3d, Option<Entity>)> = world
            .query::<(Entity, &Joint3d)>()
            .map(|(e, j)| (e.to_bits(), j.clone()))
            .collect::<Vec<_>>()
            .into_iter()
            .map(|(key, j)| {
                let other = (!j.other.is_empty())
                    .then(|| {
                        world
                            .query::<(Entity, &engine_ecs::Name)>()
                            .find(|(_, n)| n.as_str() == j.other)
                            .map(|(e, _)| e)
                    })
                    .flatten();
                (key, j, other)
            })
            .collect();
        let live: std::collections::BTreeSet<u64> = wanted.iter().map(|w| w.0).collect();
        let gone: Vec<u64> = self
            .joints
            .keys()
            .filter(|k| !live.contains(k))
            .copied()
            .collect();
        for key in gone {
            if let Some(old) = self.joints.remove(&key) {
                self.rapier.impulse_joints.remove(old.handle, true);
            }
        }
        for (key, joint, other) in wanted {
            let Some(a) = self.tracked.get(&key).map(|t| t.body) else {
                continue;
            };
            let b = match other {
                Some(e) => match self.tracked.get(&e.to_bits()) {
                    Some(t) => t.body,
                    None => continue,
                },
                None => self.world_anchor(),
            };
            if self
                .joints
                .get(&key)
                .is_some_and(|j| j.joint == joint && j.bodies == (a, b))
            {
                continue;
            }
            if let Some(old) = self.joints.remove(&key) {
                self.rapier.impulse_joints.remove(old.handle, true);
            }
            let (pa, pb) = (to_r(joint.anchor_a), to_r(joint.anchor_b));
            let data: rp::GenericJoint = match joint.kind {
                Joint3dKind::Fixed => rp::FixedJointBuilder::new()
                    .local_anchor1(pa)
                    .local_anchor2(pb)
                    .into(),
                Joint3dKind::Hinge { axis, limits } => {
                    let mut hinge = rp::RevoluteJointBuilder::new(to_r(axis.normalize_or(Vec3::Y)))
                        .local_anchor1(pa)
                        .local_anchor2(pb);
                    if limits[0] < limits[1] {
                        hinge = hinge.limits([limits[0].to_radians(), limits[1].to_radians()]);
                    }
                    hinge.into()
                }
                Joint3dKind::Ball => rp::SphericalJointBuilder::new()
                    .local_anchor1(pa)
                    .local_anchor2(pb)
                    .into(),
                Joint3dKind::Rope { length } => rp::RopeJointBuilder::new(length.max(0.0))
                    .local_anchor1(pa)
                    .local_anchor2(pb)
                    .into(),
            };
            let handle = self.rapier.impulse_joints.insert(a, b, data, true);
            self.joints.insert(
                key,
                JointTrack {
                    joint,
                    bodies: (a, b),
                    handle,
                },
            );
        }
    }

    /// 월드 점에 잇는 관절의 상대 (원점의 고정 몸 하나).
    fn world_anchor(&mut self) -> rp::RigidBodyHandle {
        if let Some(h) = self.anchor
            && self.rapier.bodies.get(h).is_some()
        {
            return h;
        }
        let h = self.rapier.bodies.insert(rp::RigidBodyBuilder::fixed());
        self.anchor = Some(h);
        h
    }

    /// 지금 관절들: (엔티티, 종류 이름, 두 고정점 사이 거리 m).
    #[must_use]
    pub fn joint_report(&self) -> Vec<(Entity, String, f32)> {
        self.joints
            .iter()
            .filter_map(|(key, j)| {
                let a = self.rapier.bodies.get(j.bodies.0)?;
                let b = self.rapier.bodies.get(j.bodies.1)?;
                let pa = a.position().transform_point(to_r(j.joint.anchor_a));
                let pb = b.position().transform_point(to_r(j.joint.anchor_b));
                let kind = format!("{:?}", j.joint.kind);
                Some((entity_of(u128::from(*key)), kind, from_r(pa - pb).length()))
            })
            .collect()
    }

    /// 캐릭터를 쓸어 옮긴다 (발판 이동 포함). 다음 위치를 키네마틱 몸에 넣고 `Transform`에 바로 쓴다.
    fn move_characters(&mut self, world: &mut World, gravity: Vec3, dt: f32) {
        let movers: Vec<(Entity, u64)> = world
            .query::<(Entity, &CharacterController3d)>()
            .map(|(e, _)| (e, e.to_bits()))
            .collect();
        if movers.is_empty() {
            return;
        }
        // rapier 컨트롤러는 키네마틱 바닥 위에서 바닥을 떠오르게 하는 보정을 지워 멈춘다.
        // 캐릭터 질의에서는 키네마틱 몸을 고정 몸으로 보이게 하고, 발판 이동은 아래에서 직접 더한다.
        let mut solid = self.rapier.bodies.clone();
        for (_, body) in solid.iter_mut() {
            if body.is_kinematic() {
                body.set_body_type(rp::RigidBodyType::Fixed, false);
            }
        }
        for (entity, key) in movers {
            let Some(tracked) = self.tracked.get(&key).cloned() else {
                continue;
            };
            let Some(mut controller) = world.get::<CharacterController3d>(entity).cloned() else {
                continue;
            };
            let platform = controller
                .state
                .ground
                .and_then(|g| self.tracked.get(&g.to_bits()))
                .filter(|g| g.kind() == BodyKind3d::Kinematic)
                .and_then(|g| self.rapier.bodies.get(g.body))
                .map_or(Vec3::ZERO, |b| from_r(b.linvel()) * dt);
            let desired = controller.begin_tick(gravity, dt) + platform;
            let (moved, state) = self.sweep(&solid, &tracked, &controller, desired, dt);
            controller.end_tick(state, dt);
            let translation = tracked.translation + moved.as_dvec3();
            if let Some(body) = self.rapier.bodies.get_mut(tracked.body) {
                body.set_next_kinematic_position(pose(translation, tracked.rotation));
            }
            if let Some(t) = self.tracked.get_mut(&key) {
                t.translation = translation;
            }
            if let Some(transform) = world.get_mut::<Transform>(entity) {
                transform.translation = translation;
            }
            if let Some(c) = world.get_mut::<CharacterController3d>(entity) {
                *c = controller;
            }
        }
    }

    /// rapier 캐릭터 컨트롤러로 한 번 쓸어 본다: (실제 이동, 접촉 상태).
    fn sweep(
        &self,
        bodies: &rp::RigidBodySet,
        tracked: &Tracked,
        controller: &CharacterController3d,
        desired: Vec3,
        dt: f32,
    ) -> (Vec3, CharacterState3d) {
        let Some(collider) = self.rapier.colliders.get(tracked.collider) else {
            return (Vec3::ZERO, CharacterState3d::default());
        };
        let rising = controller.velocity.y > 0.0;
        let kcc = rapier3d::control::KinematicCharacterController {
            up: to_r(Vec3::Y),
            slide: true,
            max_slope_climb_angle: controller.max_slope.to_radians(),
            min_slope_slide_angle: controller.max_slope.to_radians(),
            autostep: None,
            snap_to_ground: (!rising && controller.snap > 0.0).then_some(
                rapier3d::control::CharacterLength::Absolute(controller.snap),
            ),
            ..rapier3d::control::KinematicCharacterController::default()
        };
        let filter = rp::QueryFilter::default()
            .exclude_rigid_body(tracked.body)
            .exclude_sensors();
        let r = &self.rapier;
        let queries = r.broad_phase.as_query_pipeline(
            r.narrow_phase.query_dispatcher(),
            bodies,
            &r.colliders,
            filter,
        );
        let mut state = CharacterState3d::default();
        let walkable = controller.max_slope.to_radians().cos();
        let lift = if controller.state.grounded && !rising {
            step_up(
                &queries,
                collider,
                controller.step_height,
                desired,
                walkable,
            )
        } else {
            Vec3::ZERO
        };
        let start = rp::Pose::from_parts(
            collider.position().translation + to_r(lift),
            collider.position().rotation,
        );
        let result = kcc.move_shape(
            dt,
            &queries,
            collider.shape(),
            &start,
            to_r(desired),
            |hit| {
                let normal = from_r(hit.hit.normal1);
                let other = self
                    .rapier
                    .colliders
                    .get(hit.handle)
                    .map(|c| entity_of(c.user_data));
                if normal.y >= walkable {
                    state.ground = other;
                    state.ground_normal = normal;
                } else if normal.y <= -0.7 {
                    state.on_ceiling = true;
                } else if normal.y.abs() < walkable {
                    state.on_wall = true;
                    state.wall_normal = normal;
                }
            },
        );
        state.grounded = result.grounded || lift.y > 0.0;
        state.sliding = result.is_sliding_down_slope;
        if state.grounded && state.ground.is_none() {
            let feet = start.translation + to_r(from_r(result.translation));
            let ray = rp::Ray::new(feet, to_r(-Vec3::Y));
            if let Some((handle, hit)) = queries.cast_ray_and_get_normal(&ray, 5.0, true) {
                state.ground = self
                    .rapier
                    .colliders
                    .get(handle)
                    .map(|c| entity_of(c.user_data));
                state.ground_normal = from_r(hit.normal);
            }
        }
        (lift + from_r(result.translation), state)
    }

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

/// 계단 오르기: 수평 이동이 벽에 막히면 `height`만큼 들고, 앞이 비었고 그 아래가 걸을 수 있는 면이면 그 높이(와 앞으로 조금)만큼 옮길 양.
fn step_up(
    queries: &rp::QueryPipeline<'_>,
    collider: &rp::Collider,
    height: f32,
    desired: Vec3,
    walkable: f32,
) -> Vec3 {
    let flat = Vec3::new(desired.x, 0.0, desired.z);
    let (Some(dir), true) = (flat.try_normalize(), height > 0.0) else {
        return Vec3::ZERO;
    };
    let shape = collider.shape();
    let pos = *collider.position();
    let cast = |from: rp::Pose, dir: Vec3, max: f32| {
        queries.cast_shape(
            &from,
            to_r(dir),
            shape,
            rapier3d::parry::query::details::ShapeCastOptions {
                target_distance: 0.0,
                stop_at_penetration: false,
                max_time_of_impact: max,
                compute_impact_geometry_on_penetration: true,
            },
        )
    };
    let reach = flat.length().max(0.05) + 0.02;
    let Some((_, wall)) = cast(pos, dir, reach) else {
        return Vec3::ZERO;
    };
    if from_r(wall.normal1).y.abs() >= walkable {
        return Vec3::ZERO;
    }
    let shifted = |offset: Vec3| rp::Pose::from_parts(pos.translation + to_r(offset), pos.rotation);
    if cast(pos, Vec3::Y, height).is_some() {
        return Vec3::ZERO;
    }
    let forward = dir * (reach + 0.05);
    if cast(shifted(Vec3::Y * height), dir, reach + 0.05).is_some() {
        return Vec3::ZERO;
    }
    let Some((_, floor)) = cast(shifted(Vec3::Y * height + forward), Vec3::NEG_Y, height) else {
        return Vec3::ZERO;
    };
    // normal1은 맞은 물체의 법선 (바닥이면 위를 향함).
    if from_r(floor.normal1).y < walkable {
        return Vec3::ZERO;
    }
    let rise = height - floor.time_of_impact + 0.01;
    if rise <= 0.01 {
        return Vec3::ZERO;
    }
    Vec3::Y * rise + dir * 0.02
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
    physics.sync_joints(world);
    physics.move_characters(world, settings.gravity, dt);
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

pub(crate) fn draw_wire(draw: &mut DebugDraw, wire: &WireShape, color: Color) {
    let up = wire.rotation * Vec3::Y;
    match &wire.shape {
        Shape3d::HeightField { size, heights, .. } => {
            let top = heights.iter().copied().fold(0.0, f32::max);
            let half = Vec3::new(size.x * 0.5, top * 0.5, size.y * 0.5);
            let center = wire.center + (wire.rotation * Vec3::new(0.0, top * 0.5, 0.0)).as_dvec3();
            draw.box3(center, wire.rotation, half, color);
        }
        Shape3d::ConvexHull { points }
        | Shape3d::TriMesh {
            vertices: points, ..
        } => {
            // 메시는 경계 상자만 그린다.
            let (lo, hi) = points.iter().fold(
                (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)),
                |(lo, hi), p| (lo.min(*p), hi.max(*p)),
            );
            if lo.x <= hi.x {
                let center = wire.center + (wire.rotation * ((lo + hi) * 0.5)).as_dvec3();
                draw.box3(center, wire.rotation, (hi - lo) * 0.5, color);
            }
        }
        Shape3d::Ball { radius } => {
            for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
                draw.circle3(wire.center, wire.rotation * axis, *radius, color);
            }
        }
        Shape3d::Cuboid { half } => draw.box3(wire.center, wire.rotation, *half, color),
        Shape3d::Capsule {
            half_height,
            radius,
        }
        | Shape3d::Cylinder {
            half_height,
            radius,
        } => {
            let (half_height, radius) = (*half_height, *radius);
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
