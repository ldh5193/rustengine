//! swarm 시나리오 테스트: 실제 씬·스크립트를 헤드리스로 돌린다 (프레임 단위로 결정적).

use std::path::PathBuf;

use engine::prelude::*;
use engine_test::{TestApp, port_difftest};
use swarm::{ChaserBrain, Enemy, Player, SwarmPlugin, Wave};

fn args() -> AppArgs {
    // 테스트는 패키지 폴더에서 돌므로 저장소의 assets를 가리킨다.
    AppArgs {
        assets: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets"),
        seed: 7,
        ..AppArgs::default()
    }
}

fn game() -> TestApp {
    TestApp::with_args(args(), |app| {
        app.add_plugins(SwarmPlugin);
    })
}

fn count<T: Component>(app: &mut TestApp) -> usize {
    app.world().query::<&T>().count()
}

/// 방향키를 돌려 가며 쏜다 (90프레임마다 방향을 바꿈) — 테스트·동등성 검사가 함께 쓰는 입력.
fn sweep(app: &mut TestApp, frame: u64) {
    const AIMS: [KeyCode; 4] = [
        KeyCode::ArrowRight,
        KeyCode::ArrowUp,
        KeyCode::ArrowLeft,
        KeyCode::ArrowDown,
    ];
    if frame % 90 == 1 {
        let index = usize::try_from(frame / 90).unwrap_or(0);
        if index > 0 {
            app.release(AIMS[(index - 1) % 4]);
        }
        app.hold(AIMS[index % 4]);
    }
}

#[test]
fn director_starts_waves_with_wait() {
    let mut app = game();
    app.step(30);
    assert_eq!(
        app.get::<Wave>("Director").number,
        0,
        "wait(1) 동안은 시작 전"
    );
    assert_eq!(count::<Enemy>(&mut app), 0);
    app.step(40);
    assert_eq!(app.get::<Wave>("Director").number, 1);
    app.step(120);
    assert_eq!(
        count::<Enemy>(&mut app),
        4,
        "웨이브 1: 0.4초 간격으로 4마리"
    );
}

#[test]
fn chasers_run_as_rust_after_promotion() {
    let mut app = game();
    app.step(90);
    let brains = count::<ChaserBrain>(&mut app);
    assert!(
        brains > 0,
        "chaser.luau가 붙어 나온 적은 Rust 버전으로 바뀐다"
    );
    let scripts: Vec<String> = app
        .world()
        .query::<&Script>()
        .map(|s| s.source.path.clone())
        .collect();
    assert!(
        !scripts.iter().any(|p| p.ends_with("chaser.luau")),
        "{scripts:?}"
    );
}

#[test]
fn shooting_kills_and_enemies_hurt() {
    let mut app = game();
    for frame in 1..=900 {
        sweep(&mut app, frame);
        app.step(1);
    }
    let player = app.get::<Player>("Player");
    assert!(player.kills > 0, "쏘면 잡는다: {player:?}");
    assert_eq!(player.score % 5, 0);
}

/// M6 승격 확인: chaser.luau(기준)와 Rust `chaser_brain`을 같은 입력으로 15초 돌려 모든 컴포넌트가 같은지.
#[test]
fn chaser_port_matches_luau() {
    let report = port_difftest(
        args(),
        |app| {
            app.add_plugins(SwarmPlugin);
        },
        900,
        1e-9,
        sweep,
    );
    assert!(report.matches(), "{report}");
}

/// 동등성 검사가 실제로 차이를 잡는지: Rust 쪽만 속도를 바꾼 가짜 승격은 어긋나야 한다.
#[test]
fn difftest_catches_a_wrong_port() {
    fn too_fast(world: &mut World) {
        for (_, enemy) in world.query::<(&ChaserBrain, &mut Enemy)>() {
            enemy.speed = 39.0;
        }
    }
    let report = port_difftest(
        args(),
        |app| {
            app.add_plugins(SwarmPlugin)
                .add_systems(Stage::Update, too_fast);
        },
        300,
        1e-9,
        |_, _| {},
    );
    let mismatch = report.mismatch.as_ref().expect("어긋나야 한다");
    assert!(mismatch.path.starts_with("Enemy.speed"), "{report}");
}

/// `port.skeleton`이 `chaser.luau`에서 승격 골격을 만든다 (`ChaserBrain`·`chaser_brain`의 출발점).
#[test]
fn skeleton_for_chaser() {
    let mut app = game();
    app.step(1);
    let result = app
        .command("port.skeleton", json!({ "script": "scripts/chaser.luau" }))
        .expect("port.skeleton");
    assert_eq!(result["writes"], json!(["Transform"]));
    assert_eq!(result["reads"], json!(["Enemy"]));
    assert_eq!(result["state"], json!(["wobble"]));
    let rust = result["rust"].as_str().unwrap_or_default();
    assert!(rust.contains("pub struct ChaserBrain"), "{rust}");
    assert!(
        rust.contains("Query<(Entity, &mut ChaserBrain, &mut Transform, &Enemy)>"),
        "{rust}"
    );
}
