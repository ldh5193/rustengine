//! 타일맵 시나리오: 충돌 층 위에 공이 서고, 명령으로 타일을 바꾸면 충돌이 따라 바뀐다.

use std::path::PathBuf;

use engine::command::json;
use engine::prelude::*;
use engine_test::TestApp;
use tiles::TilesPlugin;

fn game() -> TestApp {
    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    TestApp::with_args(
        AppArgs {
            assets,
            ..AppArgs::default()
        },
        |app| {
            app.add_plugins(TilesPlugin);
        },
    )
}

fn pos(app: &mut TestApp, name: &str) -> (f64, f64) {
    let t = app.get::<Transform>(name).translation;
    (t.x, t.y)
}

#[test]
fn ball_rests_on_tiles_and_falls_when_they_are_erased() {
    let mut app = game();
    app.step(120);
    let (_, on_platform) = pos(&mut app, "Ball");
    assert!(
        (-33.0..=-31.0).contains(&on_platform),
        "돌 발판 위 (윗면 -38 + 반지름 6): {on_platform}"
    );
    let erased = app
        .command(
            "tilemap.fill",
            json!({ "entity": "Level", "layer": "ground", "x": 8, "y": 8, "w": 4, "h": 1 }),
        )
        .unwrap_or_default();
    assert_eq!(erased["cells"], 4);
    app.step(120);
    let (x, y) = pos(&mut app, "Ball");
    assert!(
        (-65.0..=-63.0).contains(&y),
        "풀 바닥 위 (윗면 -70 + 6): {y}"
    );
    assert!(x <= 138.5, "오른쪽 벽돌 벽 (144 - 6)을 넘지 않는다: {x}");
}

#[test]
fn painted_wall_stops_the_roller() {
    let mut app = game();
    app.step(1);
    app.command("tilemap.fill", json!({ "entity": "Level", "layer": "ground", "x": 5, "y": 8, "w": 1, "h": 2, "tile": "#" }))
        .unwrap_or_default();
    app.step(240);
    let (x, _) = pos(&mut app, "Roller");
    assert!(
        (-95.0..=-85.0).contains(&x),
        "새 벽 왼쪽 면 (-80) - 반지름 6, 튕김 포함: {x}"
    );
    let picked = app
        .command(
            "tilemap.pick",
            json!({ "entity": "Level", "x": -72.0, "y": -50.0 }),
        )
        .unwrap_or_default();
    assert_eq!(picked["cell"], json!([5, 8]));
    assert_eq!(picked["tiles"][1]["tile"], "#");
}
