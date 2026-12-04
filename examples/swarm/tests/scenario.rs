//! swarm 시나리오 테스트: 실제 씬·스크립트를 헤드리스로 돌린다 (프레임 단위로 결정적).

use std::path::PathBuf;

use engine::prelude::*;
use engine_test::{TestApp, port_difftest};
use swarm::{Bullet, ChaserBrain, Enemy, Player, SwarmPlugin, Wave};

fn args() -> AppArgs {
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

#[test]
fn kills_burst_into_particles_that_clean_up() {
    let mut app = game();
    let mut burst = None;
    for frame in 1..=900 {
        sweep(&mut app, frame);
        app.step(1);
        let stats = app.command("particle.stats", json!({})).unwrap_or_default();
        if stats["alive"].as_u64().unwrap_or(0) > 0 {
            burst = Some((frame, stats));
            break;
        }
    }
    let Some((frame, stats)) = burst else {
        panic!("900프레임 안에 처치 효과가 없음");
    };
    assert_eq!(stats["alive"], 24, "프레임 {frame}: 한 번에 24개");
    app.step(60);
    let after = app.command("particle.stats", json!({})).unwrap_or_default();
    assert_eq!(
        after["emitters"].as_array().map(|e| e
            .iter()
            .filter(|e| e["entity"] == stats["emitters"][0]["entity"])
            .count()),
        Some(0),
        "1초 뒤 다 사라지고 이미터도 지워짐: {after}"
    );
}

#[test]
fn particles_do_not_touch_gameplay_random() {
    let run = |with_effect: bool| {
        let mut app = game();
        app.step(1);
        if with_effect {
            app.world().spawn((
                Transform::default(),
                ParticleEmitter::new(swarm::KILL_EFFECT),
            ));
        }
        app.step(120);
        app.world().resource::<Rng>().cloned()
    };
    assert_eq!(run(true), run(false));
}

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

#[test]
fn orbiter_flashes_on_collision_callback() {
    let mut app = game();
    app.step(1);
    app.command(
        "script.eval",
        json!({ "code": "world.spawn({ Name = 'Target', Transform = { translation = { x = 120, y = 0, z = 1 } }, \
            Sprite = { color = { r = 0.55, g = 0.75, b = 1, a = 1 }, size = { x = 10, y = 10 } }, \
            Enemy = { hp = 2, speed = 0, value = 25 }, \
            Collider = { shape = { Circle = { radius = 6 } }, layers = 2, mask = 5 }, \
            Script = { source = { path = 'scripts/orbiter.luau' } } })" }),
    )
    .expect("spawn");
    app.step(2);
    let at = app.get::<Transform>("Target").translation;
    app.world().spawn((
        Name::new("Shot"),
        Bullet {
            velocity: Vec2::ZERO,
            life: 1.0,
            shooter: 0,
        },
        Transform::from_translation(at),
        Collider::circle(2.0)
            .layers(swarm::layers::BULLET, swarm::layers::ENEMY)
            .sensor(),
    ));
    app.step(1);
    assert_eq!(
        app.get::<Enemy>("Target").hp,
        1,
        "Rust hits: 충돌 이벤트로 맞음"
    );
    let color = app.get::<Sprite>("Target").color;
    assert!(
        (color.g - 1.0).abs() < 1e-6,
        "Luau on_collision_start: 번쩍 {color:?}"
    );
    let flashes = app
        .command(
            "script.eval",
            json!({ "code": "return world.find('Target').flashes" }),
        )
        .expect("eval");
    assert_eq!(flashes["result"], 1);
    app.step(12);
    let color = app.get::<Sprite>("Target").color;
    assert!((color.g - 0.75).abs() < 1e-6, "{color:?}");
}

#[test]
fn planted_bug_two_shots_same_tick_double_kill() {
    let mut app = game();
    app.step(1);
    let at = DVec3::new(-150.0, 100.0, 1.0);
    let enemy = app.world().spawn((
        Name::new("Victim"),
        Enemy::default(),
        Transform::from_translation(at),
        Collider::circle(7.0).layers(
            swarm::layers::ENEMY,
            swarm::layers::PLAYER | swarm::layers::BULLET,
        ),
    ));
    for dx in [-1.0, 1.0] {
        app.world().spawn((
            Bullet {
                velocity: Vec2::ZERO,
                life: 1.0,
                shooter: 0,
            },
            Transform::from_translation(at + DVec3::new(dx, 0.0, 0.0)),
            Collider::circle(2.0)
                .layers(swarm::layers::BULLET, swarm::layers::ENEMY)
                .sensor(),
        ));
    }
    app.step(1);
    assert!(!app.world().contains(enemy));
    assert_eq!(
        app.get::<Player>("Player").kills,
        2,
        "버그: 한 적이 두 번 처치됨"
    );
}

#[test]
fn firing_makes_a_shot_sound() {
    let mut app = game();
    app.command("audio.bus", json!({ "name": "music", "muted": true }))
        .unwrap();
    app.step(10);
    let quiet = app
        .command("audio.capture", json!({ "seconds": 0.1 }))
        .unwrap();
    assert_eq!(quiet["silent"], true, "쏘기 전에는 조용: {quiet}");
    app.hold(KeyCode::ArrowRight);
    app.step(3);
    let status = app.command("audio.status", json!({})).unwrap();
    let shots = status["voices"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["clip"] == swarm::SHOT_SOUND)
        .count();
    assert!(shots >= 1, "{status}");
    let heard = app
        .command("audio.capture", json!({ "seconds": 0.1 }))
        .unwrap();
    assert_eq!(heard["silent"], false, "{heard}");
}
