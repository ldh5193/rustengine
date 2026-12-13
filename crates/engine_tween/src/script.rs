//! Luau 연결: `tween.to(entity, path, to, duration, ease?)`, `on_tween_done(self, name)` 콜백.

use engine_app::{App, Stage};
use engine_ecs::World;
use engine_script::{ScriptCallbacks, ScriptExtendExt, ScriptValue};

use crate::{Ease, Tween, TweenEvents, TweenTrack};

fn queue_callbacks(world: &mut World) {
    let Some(events) = world.resource::<TweenEvents>() else {
        return;
    };
    if events.finished.is_empty() {
        return;
    }
    let pending = events.finished.clone();
    let Some(queue) = world.resource_mut::<ScriptCallbacks>() else {
        return;
    };
    for (entity, name) in pending {
        queue.push(entity, "on_tween_done", vec![ScriptValue::String(name)]);
    }
}

fn ease(name: &str) -> Option<Ease> {
    [
        Ease::Linear,
        Ease::InQuad,
        Ease::OutQuad,
        Ease::InOutQuad,
        Ease::InCubic,
        Ease::OutCubic,
        Ease::InOutCubic,
        Ease::InOutSine,
        Ease::OutBack,
        Ease::OutElastic,
        Ease::OutBounce,
    ]
    .into_iter()
    .find(|e| format!("{e:?}") == name)
}

pub(crate) fn install(app: &mut App) {
    app.add_script_callback("on_tween_done", "(self: Entity, name: string) -> ()")
        .add_systems(Stage::PostUpdate, queue_callbacks)
        .add_script_function(
            "tween",
            "to",
            "(entity: Entity, path: string, to: number | {number}, duration: number, ease: string?, name: string?) -> ()",
            |world, args| {
                let Some(ScriptValue::Entity(entity)) = args.first() else {
                    return Err("entity: 엔티티가 필요합니다".to_owned());
                };
                let Some(ScriptValue::String(path)) = args.get(1) else {
                    return Err("path: 문자열이 필요합니다".to_owned());
                };
                let to: Vec<f64> = match args.get(2) {
                    Some(ScriptValue::Number(n)) => vec![*n],
                    Some(ScriptValue::List(items)) => {
                        items.iter().filter_map(ScriptValue::as_number).collect()
                    }
                    _ => return Err("to: 수나 수 배열이 필요합니다".to_owned()),
                };
                crate::Target::parse(world, path).map_err(|e| e.to_string())?;
                #[expect(clippy::cast_possible_truncation, reason = "스크립트 수(f64)로 받은 초, f32 정밀도면 충분")]
                let duration = args.get(3).and_then(ScriptValue::as_number).unwrap_or(0.3) as f32;
                let mut track = TweenTrack::to(path.clone(), to, duration);
                if let Some(ScriptValue::String(name)) = args.get(4) {
                    track.ease = ease(name).ok_or_else(|| format!("모르는 곡선 `{name}`"))?;
                }
                if let Some(ScriptValue::String(name)) = args.get(5) {
                    track.name.clone_from(name);
                }
                if let Some(tween) = world.get_mut::<Tween>(*entity) {
                    tween.add(track);
                } else {
                    world.insert(*entity, Tween::new(track));
                }
                Ok(ScriptValue::Nil)
            },
        );
}
