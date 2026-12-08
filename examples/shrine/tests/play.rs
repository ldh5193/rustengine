//! shrine 시나리오 테스트: 골짜기 씬을 헤드리스로 돌려 칼질·피격·불씨·사당 도착을 확인한다.

use std::path::PathBuf;

use engine::command::json;
use engine::prelude::*;
use engine_test::TestApp;
use shrine::{Hero, ShrinePlugin, ShrineProgress};

fn game() -> TestApp {
    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let saved = std::env::temp_dir().join(format!("shrine-test-{}", std::process::id()));
    let mut app = TestApp::with_args(
        AppArgs {
            assets,
            log_dir: saved.join("logs"),
            ..AppArgs::default()
        },
        |app| {
            app.add_plugins(ShrinePlugin);
        },
    );
    app.step(10);
    app
}

fn put(app: &mut TestApp, name: &str, x: f64, y: f64, z: f64) {
    let entity = app.entity(name).map_or_else(String::new, |e| e.to_string());
    let moved = app.command(
        "component.set",
        json!({ "entity": entity, "component": "Transform", "path": "translation", "value": { "x": x, "y": y, "z": z } }),
    );
    assert!(moved.is_ok(), "{moved:?}");
}

#[test]
fn three_sword_hits_fell_a_golem() {
    let mut app = game();
    put(&mut app, "Player", 0.0, 2.6, 22.0);
    for _ in 0..3 {
        put(&mut app, "Golem1", 0.0, 2.6, 20.8);
        app.step(2);
        app.tap(KeyCode::J).step(40);
    }
    assert!(
        app.entity("Golem1").is_none(),
        "골렘 체력 3 = 세 번에 쓰러짐"
    );
}

#[test]
fn a_golem_in_reach_hurts_once_per_second() {
    let mut app = game();
    put(&mut app, "Player", 0.0, 2.6, 22.0);
    put(&mut app, "Golem2", 1.0, 2.6, 22.0);
    app.step(90);
    let hp = app.get::<Hero>("Player").hp;
    assert!(
        (3..=4).contains(&hp),
        "1.5초에 한두 번 맞음 (무적 0.8초): {hp}"
    );
}

#[test]
fn embers_then_shrine_clears_and_records() {
    let mut app = game();
    for (ember, x, y, z) in [
        ("Ember1", -20.0, 3.3, -15.0),
        ("Ember2", 22.0, 4.0, -18.0),
        ("Ember3", 25.0, 4.1, 15.0),
    ] {
        put(&mut app, "Player", x, y, z);
        app.step(3);
        assert!(app.entity(ember).is_none(), "{ember}를 주움");
    }
    assert_eq!(app.get::<Hero>("Player").embers, 3);
    put(&mut app, "Player", 0.0, 2.5, 2.2);
    app.step(5);
    let state = app.command("state.get", json!({})).unwrap_or_default();
    assert_eq!(state["current"], "clear");
    assert!(app.get::<ShrineProgress>("Progress").best_time > 0.0);
}

#[test]
fn a_sword_hit_knocks_the_golem_back() {
    let mut app = game();
    put(&mut app, "Player", 0.0, 2.6, 22.0);
    put(&mut app, "Golem1", 0.0, 2.6, 20.8);
    app.step(2);
    let before = app.get::<Transform>("Golem1").translation.z;
    app.tap(KeyCode::J).step(15);
    let after = app.get::<Transform>("Golem1").translation.z;
    assert!(
        before - after > 0.5,
        "칼 반대쪽(-z)으로 밀림: {before:.2} → {after:.2}"
    );
}
