//! 3D 샌드박스 시나리오: 실제 레벨을 헤드리스로 돌리고, 소리는 녹음 탭으로 듣는다.

use std::path::PathBuf;

use engine::prelude::*;
use engine_test::TestApp;
use sandbox3d::{FLOORS, Sandbox3dPlugin, TOWER, throw_ball};

fn sandbox() -> TestApp {
    let args = AppArgs {
        assets: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets"),
        ..AppArgs::default()
    };
    TestApp::with_args(args, |app| {
        app.add_plugins(Sandbox3dPlugin);
    })
}

fn top(app: &mut TestApp) -> DVec3 {
    app.get::<Transform>(&format!("Box{}", FLOORS - 1))
        .translation
}

#[test]
fn tower_stands_for_three_seconds() {
    let mut app = sandbox();
    app.step(30);
    let start = top(&mut app);
    app.step(180);
    let end = top(&mut app);
    assert!((end - start).length() < 0.02, "{start} → {end}");
    assert!(end.y > 9.4, "맨 위 높이 {}", end.y);
    assert!((end.x - TOWER.x).abs() < 0.05 && (end.z - TOWER.z).abs() < 0.05);
}

#[test]
fn thrown_ball_topples_tower_with_impact_sounds() {
    let mut app = sandbox();
    app.step(30);
    throw_ball(
        app.world(),
        DVec3::new(0.0, 6.0, 8.0),
        Vec3::new(0.0, 0.0, -24.0),
    );
    app.step(150);
    let end = top(&mut app);
    assert!(end.y < 6.0, "맨 위 상자가 떨어짐: {end}");
    let capture = app
        .command("audio.capture", json!({ "seconds": 2.5 }))
        .unwrap();
    let loud = capture["envelope"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v.as_f64().unwrap_or(0.0) > 0.02)
        .count();
    assert!(loud >= 3, "충돌음이 여러 번: {capture}");
}

#[test]
fn roller_rolls_off_the_ramp() {
    let mut app = sandbox();
    app.step(240);
    let ball = app.get::<Transform>("Roller").translation;
    assert!(ball.x < 4.0, "아래쪽(-x)으로 굴러감: {ball}");
    assert!(ball.y < 0.6, "바닥: {ball}");
}

#[test]
fn generator_hum_is_heard_on_the_left() {
    let mut app = sandbox();
    app.step(60);
    let status = app.command("audio.status", json!({})).unwrap();
    let hum = status["voices"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["name"] == "Generator")
        .cloned()
        .unwrap_or_default();
    assert_eq!(hum["looping"], true, "{status}");
    let near = app
        .command("audio.capture", json!({ "seconds": 0.5 }))
        .unwrap();
    let rms = |c: &Json, i: usize| c["rms"][i].as_f64().unwrap();
    assert!(rms(&near, 0) > rms(&near, 1) * 1.3, "왼쪽이 크다: {near}");
    let generator = app.entity("Generator").unwrap();
    app.world()
        .get_mut::<Transform>(generator)
        .unwrap()
        .translation = DVec3::new(-30.0, 0.6, -20.0);
    app.step(30);
    let far = app
        .command("audio.capture", json!({ "seconds": 0.3 }))
        .unwrap();
    assert!(
        rms(&far, 0) < rms(&near, 0) * 0.5,
        "멀면 작다: {near} / {far}"
    );
}
