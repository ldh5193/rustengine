//! 캐릭터 컨트롤러: 쓸기(sweep)로 움직이고 계단을 오른다.

use crate::{CharacterController3d, CharacterState3d};

use engine_ecs::{Entity, World};
use engine_transform::Transform;
use glam::Vec3;
use rapier3d::prelude as rp;

use crate::BodyKind3d;

use super::{PhysicsWorld3d, Tracked, entity_of, from_r, pose, to_r};

impl PhysicsWorld3d {
    /// 캐릭터를 쓸어 옮긴다 (발판 이동 포함). 다음 위치를 키네마틱 몸에 넣고 `Transform`에 바로 쓴다.
    pub(super) fn move_characters(&mut self, world: &mut World, gravity: Vec3, dt: f32) {
        let movers: Vec<(Entity, u64)> = world
            .query::<(Entity, &CharacterController3d)>()
            .map(|(e, _)| (e, e.to_bits()))
            .collect();
        if movers.is_empty() {
            return;
        }
        // rapier 컨트롤러는 키네마틱 바닥 위에서 멈추므로 질의 동안만 고정 몸으로 보이게 한다.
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
    pub(super) fn sweep(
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
