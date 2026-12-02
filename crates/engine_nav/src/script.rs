//! Luau 연결: `nav.path(x0, y0, x1, y1)` → 점 목록 `{ {x, y}, .. }` 또는 nil.

use engine_app::App;
use engine_script::{ScriptExtendExt, ScriptValue};
use glam::DVec2;

use crate::NavGrids;

pub(crate) fn install(app: &mut App) {
    app.add_script_type("--- nav.path 결과의 점\ntype NavPoint = { x: number, y: number }")
        .add_script_function(
            "nav",
            "path",
            "(x0: number, y0: number, x1: number, y1: number) -> { NavPoint }?",
            |world, args| {
                let n = |i: usize| args.get(i).and_then(ScriptValue::as_number).unwrap_or(0.0);
                let grids = world.resource::<NavGrids>().ok_or("NavGrids가 없습니다")?;
                Ok(grids
                    .find_path(DVec2::new(n(0), n(1)), DVec2::new(n(2), n(3)))
                    .map_or(ScriptValue::Nil, |path| {
                        ScriptValue::List(
                            path.points
                                .iter()
                                .map(|p| {
                                    ScriptValue::table([
                                        ("x", ScriptValue::Number(p.x)),
                                        ("y", ScriptValue::Number(p.y)),
                                    ])
                                })
                                .collect(),
                        )
                    }))
            },
        );
}
