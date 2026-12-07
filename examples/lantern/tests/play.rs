//! lantern 시나리오 테스트: 1단계 씬을 헤드리스로 돌려 줍기·피격·도착·일시정지를 확인한다.

use std::path::PathBuf;

use engine::command::json;
use engine::prelude::*;
use engine_test::TestApp;
use lantern::{LanternPlayer, LanternPlugin, LanternProgress};

fn game() -> TestApp {
    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let saved = std::env::temp_dir().join(format!("lantern-test-{}", std::process::id()));
    let mut app = TestApp::with_args(
        AppArgs {
            assets,
            log_dir: saved.join("logs"),
            ..AppArgs::default()
        },
        |app| {
            app.add_plugins(LanternPlugin);
        },
    );
    app.step(3);
    app
}

fn put(app: &mut TestApp, x: f64, y: f64) {
    let player = app
        .entity("Player")
        .map_or_else(String::new, |e| e.to_string());
    let moved = app.command(
        "component.set",
        json!({ "entity": player, "component": "Transform", "value": { "translation": { "x": x, "y": y, "z": 1.0 } } }),
    );
    assert!(moved.is_ok(), "{moved:?}");
}

#[test]
fn running_right_collects_the_first_coins() {
    let mut app = game();
    app.hold(KeyCode::D).step(60);
    let player = app.get::<LanternPlayer>("Player");
    assert!(player.coins >= 3, "첫 동전 줄 (6~8번 칸): {}", player.coins);
    assert!(player.time > 0.9, "진행 시간이 흐른다: {}", player.time);
}

#[test]
fn falling_into_a_pit_costs_a_heart_and_returns_to_the_checkpoint() {
    let mut app = game();
    let start = app.get::<Transform>("Player").translation;
    put(&mut app, 280.0, 60.0);
    app.step(90);
    let player = app.get::<LanternPlayer>("Player");
    let at = app.get::<Transform>("Player").translation;
    assert_eq!(player.hearts, 2);
    assert!(
        (at.x - start.x).abs() < 1.0,
        "체크포인트(시작 자리)로: {at:?}"
    );
}

#[test]
fn reaching_the_flag_clears_and_records_the_best() {
    let mut app = game();
    app.hold(KeyCode::D).step(30);
    let coins = app.get::<LanternPlayer>("Player").coins;
    put(&mut app, 970.0, 46.0);
    app.step(5);
    let state = app.command("state.get", json!({})).unwrap_or_default();
    assert_eq!(state["current"], "clear");
    let best = app.get::<LanternProgress>("Progress");
    assert_eq!(best.best_coins, coins);
    assert!(best.best_time > 0.0);
}

#[test]
fn pause_freezes_play_and_shows_the_menu() {
    let mut app = game();
    let paused = app
        .command("lantern.pause", json!({ "paused": true }))
        .unwrap_or_default();
    assert_eq!(paused["paused"], true);
    let before = app.get::<Transform>("Player").translation.x;
    app.hold(KeyCode::D).step(30);
    assert!(
        (app.get::<Transform>("Player").translation.x - before).abs() < 1e-9,
        "멈춘 동안 움직이지 않는다"
    );
    assert!(app.get::<UiNode>("PauseMenu").visible);
    app.command("lantern.pause", json!({ "paused": false }))
        .unwrap_or_default();
    app.step(30);
    assert!(app.get::<Transform>("Player").translation.x > before + 20.0);
}
