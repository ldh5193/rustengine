//! Luau 연결: `audio.play(clip, bus?)`, `audio.play_at(clip, x, y, z, volume_db?)`, `audio.bus(name, db, fade?)`.

use engine_app::App;
use engine_script::{ScriptExtendExt, ScriptValue};
use glam::DVec3;

use crate::{Audio, AudioBuses};

fn text(args: &[ScriptValue], index: usize, name: &str) -> Result<String, String> {
    match args.get(index) {
        Some(ScriptValue::String(s)) => Ok(s.clone()),
        _ => Err(format!(
            "{}번째 인자 `{name}`: 문자열이 필요합니다",
            index + 1
        )),
    }
}

fn number(args: &[ScriptValue], index: usize, name: &str) -> Result<f64, String> {
    args.get(index)
        .and_then(ScriptValue::as_number)
        .ok_or_else(|| format!("{}번째 인자 `{name}`: 수가 필요합니다", index + 1))
}

pub(crate) fn install(app: &mut App) {
    app.add_script_function(
        "audio",
        "play",
        "(clip: string, bus: string?) -> ()",
        |world, args| {
            let clip = text(args, 0, "clip")?;
            let audio = world.resource_mut::<Audio>().ok_or("Audio가 없습니다")?;
            match args.get(1) {
                Some(ScriptValue::String(bus)) => audio.play_on(bus, &clip),
                _ => audio.play(&clip),
            }
            Ok(ScriptValue::Nil)
        },
    )
    .add_script_function(
        "audio",
        "bus",
        "(name: string, db: number, fade: number?) -> ()",
        |world, args| {
            let name = text(args, 0, "name")?;
            #[expect(
                clippy::cast_possible_truncation,
                reason = "스크립트 수(f64)로 받은 dB·초, f32 정밀도면 충분"
            )]
            let (db, fade) = (
                number(args, 1, "db")? as f32,
                args.get(2).and_then(ScriptValue::as_number).unwrap_or(0.0) as f32,
            );
            world
                .resource_mut::<AudioBuses>()
                .ok_or("AudioBuses가 없습니다")?
                .fade_to(&name, db, fade);
            Ok(ScriptValue::Nil)
        },
    )
    .add_script_function(
        "audio",
        "play_at",
        "(clip: string, x: number, y: number, z: number, volume_db: number?) -> ()",
        |world, args| {
            let clip = text(args, 0, "clip")?;
            let at = DVec3::new(
                number(args, 1, "x")?,
                number(args, 2, "y")?,
                number(args, 3, "z")?,
            );
            #[expect(
                clippy::cast_possible_truncation,
                reason = "스크립트 수(f64)로 받은 dB, f32 정밀도면 충분"
            )]
            let volume = args.get(4).and_then(ScriptValue::as_number).unwrap_or(0.0) as f32;
            world
                .resource_mut::<Audio>()
                .ok_or("Audio가 없습니다")?
                .play_at(&clip, at, volume);
            Ok(ScriptValue::Nil)
        },
    );
}
