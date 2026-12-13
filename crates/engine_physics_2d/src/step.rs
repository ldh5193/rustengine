//! 고정 틱 한 번: 동기화 → 적분·충돌 해소 → 이벤트, 디버그 그리기.

use engine_ecs::{Entity, Res, ResMut, World};
use engine_graphics::{Color, DebugDraw};
use glam::DVec2;

use crate::PhysicsSettings;
use crate::dynamics::Solver;
use crate::events::CollisionEvents;
use crate::geometry::WorldShape;
use crate::joints::Joint2d;
use crate::world::Body;
use crate::world::PhysicsWorld;
use crate::{dynamics, geometry, joints};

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
    #[cfg(feature = "script")]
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
    crate::script::queue_callbacks(
        world,
        &events.started[started_before..],
        &events.ended[ended_before..],
    );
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
                if j == i || other.sensor || me.sensor || !me.interacts(other.layers, other.mask) {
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

pub(crate) fn clear_events(mut events: ResMut<CollisionEvents>) {
    events.started.clear();
    events.ended.clear();
}

pub(crate) fn draw_colliders(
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
