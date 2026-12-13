//! Luau 연결: `tilemap.get(map, x, y, layer?)`, `tilemap.set(map, x, y, tile, layer?)`.

use engine_app::App;
use engine_script::{ScriptExtendExt, ScriptValue};

use crate::Tilemap;

fn cell(args: &[ScriptValue], index: usize, name: &str) -> Result<usize, String> {
    let n = args
        .get(index)
        .and_then(ScriptValue::as_number)
        .ok_or_else(|| format!("{}번째 인자 `{name}`: 수가 필요합니다", index + 1))?;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "칸 좌표 (0 이상 정수)"
    )]
    if n >= 0.0 {
        Ok(n as usize)
    } else {
        Err(format!("`{name}`은 0 이상이어야 합니다"))
    }
}

fn layer(map: &Tilemap, args: &[ScriptValue], index: usize) -> Result<usize, String> {
    let name = match args.get(index) {
        Some(ScriptValue::String(s)) => s.clone(),
        Some(ScriptValue::Number(n)) => format!("{n}"),
        _ => String::new(),
    };
    map.layer_index(&name)
        .ok_or_else(|| format!("층 `{name}`이 없습니다"))
}

pub(crate) fn install(app: &mut App) {
    app.add_script_function(
        "tilemap",
        "get",
        "(map: Entity, x: number, y: number, layer: (string | number)?) -> string",
        |world, args| {
            let entity = args
                .first()
                .and_then(ScriptValue::as_entity)
                .ok_or("map: 엔티티가 필요합니다")?;
            let map = world.get::<Tilemap>(entity).ok_or("Tilemap이 없습니다")?;
            let index = layer(map, args, 3)?;
            Ok(ScriptValue::String(
                map.tile(index, cell(args, 1, "x")?, cell(args, 2, "y")?)
                    .to_string(),
            ))
        },
    )
    .add_script_function(
        "tilemap",
        "set",
        "(map: Entity, x: number, y: number, tile: string, layer: (string | number)?) -> ()",
        |world, args| {
            let entity = args
                .first()
                .and_then(ScriptValue::as_entity)
                .ok_or("map: 엔티티가 필요합니다")?;
            let (x, y) = (cell(args, 1, "x")?, cell(args, 2, "y")?);
            let symbol = match args.get(3) {
                Some(ScriptValue::String(s)) => s.chars().next().unwrap_or('.'),
                _ => '.',
            };
            let map = world
                .get_mut::<Tilemap>(entity)
                .ok_or("Tilemap이 없습니다")?;
            let index = layer(map, args, 4)?;
            map.set_tile(index, x, y, symbol)
                .map_err(|e| e.to_string())?;
            Ok(ScriptValue::Nil)
        },
    );
}
