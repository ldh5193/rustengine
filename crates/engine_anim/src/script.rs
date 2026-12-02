//! Luau 연결: `on_animation_event(self, name, clip)` 콜백.

use engine_app::{App, Stage};
use engine_ecs::World;
use engine_script::{ScriptCallbacks, ScriptExtendExt, ScriptValue};

use crate::AnimationEvents;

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
    .add_systems(Stage::PostUpdate, queue_callbacks);
}
