//! Luau 연결: `on_animation_event(self, name, clip)` 콜백, `anim.set(entity, param, value)`·`anim.trigger(entity, name)`.

use engine_app::{App, Stage};
use engine_ecs::World;
use engine_script::{ScriptCallbacks, ScriptExtendExt, ScriptValue};

use crate::{AnimationEvents, SpriteAnimator};

fn queue_callbacks(world: &mut World) {
    let Some(events) = world.resource::<AnimationEvents>() else {
        return;
    };
    if events.events.is_empty() {
        return;
    }
    let pending: Vec<_> = events.events.clone();
    let Some(queue) = world.resource_mut::<ScriptCallbacks>() else {
        return;
    };
    for (entity, clip, name) in pending {
        queue.push(
            entity,
            "on_animation_event",
            vec![ScriptValue::String(name), ScriptValue::String(clip)],
        );
    }
}

pub(crate) fn install(app: &mut App) {
    app.add_script_callback(
        "on_animation_event",
        "(self: Entity, name: string, clip: string) -> ()",
    )
    .add_systems(Stage::PostUpdate, queue_callbacks)
    .add_script_function(
        "anim",
        "set",
        "(entity: Entity, param: string, value: number) -> ()",
        |world, args| {
            let (Some(ScriptValue::Entity(e)), Some(ScriptValue::String(param)), Some(value)) = (
                args.first(),
                args.get(1),
                args.get(2).and_then(ScriptValue::as_number),
            ) else {
                return Err("(entity, param, value)가 필요합니다".to_owned());
            };
            let animator = world
                .get_mut::<SpriteAnimator>(*e)
                .ok_or("SpriteAnimator가 없습니다")?;
            #[expect(clippy::cast_possible_truncation, reason = "매개변수는 f32")]
            animator.set(param, value as f32);
            Ok(ScriptValue::Nil)
        },
    )
    .add_script_function(
        "anim",
        "trigger",
        "(entity: Entity, name: string) -> ()",
        |world, args| {
            let (Some(ScriptValue::Entity(e)), Some(ScriptValue::String(name))) =
                (args.first(), args.get(1))
            else {
                return Err("(entity, name)이 필요합니다".to_owned());
            };
            world
                .get_mut::<SpriteAnimator>(*e)
                .ok_or("SpriteAnimator가 없습니다")?
                .trigger(name);
            Ok(ScriptValue::Nil)
        },
    );
}
