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

fn ground_at(app: &mut TestApp, x: f64, y: f64) -> String {
    app.command("tilemap.pick", json!({ "entity": "Level", "x": x, "y": y }))
        .unwrap_or_default()["tiles"][1]["tile"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

#[test]
fn seeker_walks_around_the_platform_without_entering_walls() {
    let mut app = game();
    let mut status = String::new();
    for _ in 0..600 {
        app.step(1);
        let (x, y) = pos(&mut app, "Seeker");
        assert_eq!(ground_at(&mut app, x, y), ".", "({x:.1}, {y:.1})가 벽 안");
        status = app
            .command("nav.status", json!({ "entity": "Seeker" }))
            .unwrap_or_default()["agents"][0]["status"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        if status == "arrived" {
            break;
        }
    }
    assert_eq!(status, "arrived");
    let (x, y) = pos(&mut app, "Seeker");
    assert!(
        (x - 60.0).abs() < 2.5 && (y + 46.0).abs() < 2.5,
        "목표 (60, -46): ({x}, {y})"
    );
}

#[test]
fn walling_off_the_goal_blocks_and_reopening_resumes() {
    let mut app = game();
    app.step(1);
    let fill = |app: &mut TestApp, tile: &str| {
        app.command(
            "tilemap.fill",
            json!({ "entity": "Level", "layer": "ground", "x": 10, "y": 0, "w": 1, "h": 10, "tile": tile }),
        )
        .unwrap_or_default();
    };
    fill(&mut app, "#");
    app.step(2);
    let blocked = app
        .command("nav.status", json!({ "entity": "Seeker" }))
        .unwrap_or_default();
    assert_eq!(blocked["agents"][0]["status"], "blocked", "{blocked}");
    fill(&mut app, ".");
    app.step(2);
    let moving = app
        .command("nav.status", json!({ "entity": "Seeker" }))
        .unwrap_or_default();
    assert_eq!(moving["agents"][0]["status"], "moving", "{moving}");
    let path = app
        .command(
            "nav.path",
            json!({ "x0": -60.0, "y0": -46.0, "x1": 60.0, "y1": -46.0 }),
        )
        .unwrap_or_default();
    assert_eq!(path["found"], true);
    assert!(
        path["points"].as_array().map_or(0, Vec::len) >= 3,
        "발판을 돌아감: {path}"
    );
    assert!(
        path["length"].as_f64().unwrap_or(0.0) > 120.0,
        "직선(120)보다 길다: {path}"
    );
}
