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
        (-65.0..=-50.0).contains(&y),
        "풀 바닥(윗면 -70 + 6)이나 오른쪽 벽 앞 경사 위: {y}"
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

fn view(app: &mut TestApp) -> (CameraView2d, [DVec2; 2]) {
    let world = app.world();
    let view = world
        .resource::<CameraView2d>()
        .copied()
        .unwrap_or_default();
    let viewport = world.resource::<Viewport>().copied().unwrap_or_default();
    (view, view.visible(viewport))
}

#[test]
fn camera_follows_the_roller_inside_the_map_and_shake_fades() {
    let mut app = game();
    app.step(1);
    let camera = app.entity("Camera").unwrap();
    app.world().get_mut::<Camera2d>(camera).unwrap().zoom = 6.0;
    let mut seen = Vec::new();
    for _ in 0..8 {
        app.step(30);
        let (x, _) = pos(&mut app, "Roller");
        let (view, [lo, hi]) = view(&mut app);
        assert!(
            lo.x >= -160.0 && hi.x <= 160.0 && lo.y >= -90.0 && hi.y <= 90.0,
            "맵 밖을 보이지 않는다: {lo} ~ {hi}"
        );
        assert!(
            (view.position.x - x).abs() <= 40.0 || hi.x >= 159.9 || lo.x <= -159.9,
            "데드존 24 + 지연(속도 80 × 0.15초) 안에서 따라간다, 경계에 닿으면 멈춤: 카메라 {} 공 {x}",
            view.position.x
        );
        seen.push(view.position.x);
    }
    assert!(
        seen.last().unwrap() - seen[0] > 50.0,
        "굴러가는 쪽으로 움직였다: {seen:?}"
    );

    app.command("camera.shake", json!({ "trauma": 1.0 }))
        .unwrap();
    app.step(1);
    let still = app.get::<Transform>("Camera").translation;
    let (shaken, _) = view(&mut app);
    assert!(
        (shaken.position - still).truncate().length() > 0.5,
        "흔들림은 화면에만"
    );
    app.step(60);
    let (calm, _) = view(&mut app);
    let still = app.get::<Transform>("Camera").translation;
    assert!(
        (calm.position - still).truncate().length() < 0.2,
        "트라우마가 1초 안에 사라진다"
    );
}

#[test]
fn balls_roll_down_slope_tiles() {
    let mut app = game();
    app.step(1);
    for (name, x) in [("LeftDrop", -139.0), ("RightDrop", 139.0)] {
        app.command(
            "entity.spawn",
            json!({ "name": name, "components": {
                "Transform": { "translation": { "x": x, "y": -40.0 } },
                "Collider": { "shape": { "Circle": { "radius": 3.0 } } },
                "RigidBody": {},
            }}),
        )
        .unwrap_or_default();
    }
    app.step(90);
    let (left, _) = pos(&mut app, "LeftDrop");
    let (right, _) = pos(&mut app, "RightDrop");
    assert!(
        left > -125.0,
        "왼쪽 내리막 경사에서 오른쪽으로 굴러 내려간다: {left}"
    );
    assert!(
        right < 125.0,
        "오른쪽 오르막 경사에서 왼쪽으로 굴러 내려간다: {right}"
    );
}
