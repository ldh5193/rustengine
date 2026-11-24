//! Luau 연결 (`script` 기능): 엔티티 스크립트의 충돌 콜백과 `physics.*` 함수.
//!
//! ```lua
//! function Orbiter.on_collision_start(self: Entity, other: Entity)
//!     if other:has("Bullet") then self.Sprite.color.r = 1 end
//! end
//! local hit = physics.raycast(x, y, 1, 0)          -- { entity, x, y, nx, ny, distance }?
//! for _, e in physics.overlap_circle(x, y, 40) do ... end
//! ```

use engine_app::App;
use engine_ecs::{Entity, World};
use engine_script::{ScriptCallbacks, ScriptExtendExt, ScriptValue};
use glam::DVec2;

use crate::{Collision, PhysicsWorld};

/// 이번 틱의 이벤트를 양쪽 엔티티 스크립트의 콜백으로 보낸다.
pub(crate) fn queue_callbacks(
    world: &mut World,
    started: &[Collision],
    ended: &[(Entity, Entity)],
) {
    let Some(queue) = world.resource_mut::<ScriptCallbacks>() else {
        return;
    };
    for c in started {
        queue.push(c.a, "on_collision_start", vec![c.b.into()]);
        queue.push(c.b, "on_collision_start", vec![c.a.into()]);
    }
    for &(a, b) in ended {
        queue.push(a, "on_collision_end", vec![b.into()]);
        queue.push(b, "on_collision_end", vec![a.into()]);
    }
}

fn number(args: &[ScriptValue], index: usize, name: &str) -> Result<f64, String> {
    args.get(index)
        .and_then(ScriptValue::as_number)
        .ok_or_else(|| format!("{}번째 인자 `{name}`: 수가 필요합니다", index + 1))
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "레이어 비트: Luau 수 → u32"
)]
fn mask(args: &[ScriptValue], index: usize) -> u32 {
    args.get(index)
        .and_then(ScriptValue::as_number)
        .map_or(u32::MAX, |m| m as u32)
}

fn physics(world: &World) -> Result<&PhysicsWorld, String> {
    world
        .resource::<PhysicsWorld>()
        .ok_or_else(|| "PhysicsWorld가 없습니다".to_owned())
}

pub(crate) fn install(app: &mut App) {
    app.add_script_callback(
        "on_collision_start",
        "(self: Entity, other: Entity) -> ()",
    )
    .add_script_callback("on_collision_end", "(self: Entity, other: Entity) -> ()")
    .add_script_type(
        "--- physics.raycast 결과\n\
         type RayHit = { entity: Entity, x: number, y: number, nx: number, ny: number, distance: number }",
    )
    .add_script_function(
        "physics",
        "raycast",
        "(x: number, y: number, dx: number, dy: number, max: number?, mask: number?) -> RayHit?",
        |world, args| {
            let origin = DVec2::new(number(args, 0, "x")?, number(args, 1, "y")?);
            let dir = DVec2::new(number(args, 2, "dx")?, number(args, 3, "dy")?);
            let max = args.get(4).and_then(ScriptValue::as_number).unwrap_or(10_000.0);
            let hit = physics(world)?.raycast(origin, dir, max, mask(args, 5));
            Ok(hit.map_or(ScriptValue::Nil, |(entity, hit)| {
                ScriptValue::table([
                    ("entity", entity.into()),
                    ("x", hit.point.x.into()),
                    ("y", hit.point.y.into()),
                    ("nx", hit.normal.x.into()),
                    ("ny", hit.normal.y.into()),
                    ("distance", hit.distance.into()),
                ])
            }))
        },
    )
    .add_script_function(
        "physics",
        "overlap_circle",
        "(x: number, y: number, radius: number, mask: number?) -> { Entity }",
        |world, args| {
            let center = DVec2::new(number(args, 0, "x")?, number(args, 1, "y")?);
            let radius = number(args, 2, "radius")?;
            let found = physics(world)?.overlap_circle(center, radius, mask(args, 3));
            Ok(ScriptValue::List(found.into_iter().map(Into::into).collect()))
        },
    )
    .add_script_function(
        "physics",
        "touching",
        "(entity: Entity) -> { Entity }",
        |world, args| {
            let entity = args
                .first()
                .and_then(ScriptValue::as_entity)
                .ok_or("1번째 인자 `entity`: 엔티티가 필요합니다")?;
            let list = physics(world)?
                .touching(entity)
                .map(|(other, _)| other.into())
                .collect();
            Ok(ScriptValue::List(list))
        },
    );
}
