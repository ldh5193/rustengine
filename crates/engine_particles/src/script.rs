//! Luau 연결: `particles.spawn(effect, x, y)`.

use engine_app::App;
use engine_asset::AssetRef;
use engine_ecs::Name;
use engine_script::{ScriptExtendExt, ScriptValue};
use engine_transform::Transform;

use crate::ParticleEmitter;

pub(crate) fn install(app: &mut App) {
    app.add_script_function(
        "particles",
        "spawn",
        "(effect: string, x: number, y: number) -> Entity",
        |world, args| {
            let Some(ScriptValue::String(effect)) = args.first() else {
                return Err("effect: 문자열이 필요합니다".to_owned());
            };
            let coord = |i: usize| args.get(i).and_then(ScriptValue::as_number).unwrap_or(0.0);
            let entity = world.spawn((
                Name::new("particles"),
                Transform::from_xyz(coord(1), coord(2), 10.0),
                ParticleEmitter {
                    effect: AssetRef::path(effect.clone()),
                    despawn_when_done: true,
                    ..ParticleEmitter::default()
                },
            ));
            Ok(ScriptValue::Entity(entity))
        },
    );
}
