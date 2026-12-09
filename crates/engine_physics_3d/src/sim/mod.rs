//! rapier3d 상태와 ECS 사이의 동기화, 접촉 이벤트, 질의, 되감기 상태.

use std::collections::BTreeMap;

use crate::Joint3d;

use engine_ecs::{Entity, World};
use engine_graphics::{Color, DebugDraw};
use glam::{DVec3, Quat, Vec3};
use rapier3d::prelude as rp;

use crate::{
    BodyKind3d, Collider3d, Collision3d, CollisionEvents3d, PhysicsMaterial3d, PhysicsSettings3d,
    RigidBody3d, Shape3d, Velocity3d,
};

mod character;
mod joints;
mod queries;
mod state;
mod sync;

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
    reason = "rapier는 f32 (원점에서 수 km 안은 충분)"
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
    world.ancestors(entity).map(Entity::to_bits).collect()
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

impl PhysicsWorld3d {}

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
