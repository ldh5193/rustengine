//! Luau 연결: `scene.load(path)`, `scene.add(path)`, `scene.unload(path)`, `state.get()`, `state.set(name)`, `save.write(slot)`, `save.read(slot)`.

use engine_app::App;
use engine_script::{ScriptExtendExt, ScriptValue};

use crate::{GameState, SceneFlow};

fn text(args: &[ScriptValue], name: &str) -> Result<String, String> {
    match args.first() {
        Some(ScriptValue::String(s)) => Ok(s.clone()),
        _ => Err(format!("{name}: 문자열이 필요합니다")),
    }
}

pub(crate) fn install(app: &mut App) {
    app.add_script_function("scene", "load", "(path: string) -> ()", |world, args| {
        let path = text(args, "path")?;
        world
            .resource_mut::<SceneFlow>()
            .ok_or("SceneFlow가 없습니다")?
            .load(path);
        Ok(ScriptValue::Nil)
    })
    .add_script_function("scene", "add", "(path: string) -> ()", |world, args| {
        let path = text(args, "path")?;
        world
            .resource_mut::<SceneFlow>()
            .ok_or("SceneFlow가 없습니다")?
            .add(path);
        Ok(ScriptValue::Nil)
    })
    .add_script_function("scene", "unload", "(path: string) -> ()", |world, args| {
        let path = text(args, "path")?;
        world
            .resource_mut::<SceneFlow>()
            .ok_or("SceneFlow가 없습니다")?
            .unload(path);
        Ok(ScriptValue::Nil)
    })
    .add_script_function("state", "get", "() -> string", |world, _| {
        Ok(ScriptValue::String(
            world
                .resource::<GameState>()
                .map_or_else(String::new, |s| s.get().to_owned()),
        ))
    })
    .add_script_function("state", "set", "(name: string) -> ()", |world, args| {
        let name = text(args, "name")?;
        world
            .resource_mut::<GameState>()
            .ok_or("GameState가 없습니다")?
            .set(name);
        Ok(ScriptValue::Nil)
    })
    .add_script_function(
        "save",
        "write",
        "(slot: string) -> number",
        |world, args| {
            let slot = text(args, "slot")?;
            #[expect(clippy::cast_precision_loss, reason = "엔티티 수")]
            crate::save_slot(world, &slot)
                .map(|n| ScriptValue::Number(n as f64))
                .map_err(|e| e.to_string())
        },
    )
    .add_script_function("save", "read", "(slot: string) -> number", |world, args| {
        let slot = text(args, "slot")?;
        #[expect(clippy::cast_precision_loss, reason = "엔티티 수")]
        crate::load_slot(world, &slot)
            .map(|n| ScriptValue::Number(n as f64))
            .map_err(|e| e.to_string())
    });
}
