//! 결정성과 되감기 테스트 (복원 재시뮬레이션, 저널 재생, 플랫폼 간 해시).

use engine_app::{App, AppArgs, ClockMode};
use engine_command::{CommandRegistry, Source};
use engine_ecs::{Entity, Name, World};
use engine_time::Time;
use engine_transform::Transform;
use glam::{DVec2, Quat};
use serde_json::{Value as Json, json};

use crate::{
    Collider, CollisionEvents, PhysicsMaterial, PhysicsPlugin, RigidBody, SleepState, Velocity,
};

fn app_with(args: AppArgs, clock: ClockMode) -> App {
    let mut app = App::new();
    app.insert_resource(args)
        .set_clock(clock)
        .add_plugins(engine_scene::ScenePlugin)
        .add_plugins(engine_command::CommandPlugin)
        .add_plugins(engine_transform::TransformPlugin)
        .add_plugins(engine_graphics::GraphicsPlugin)
        .add_plugins(PhysicsPlugin);
    app
}

fn temp(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("rustengine-physics-{name}-{}", std::process::id()))
}

fn headless() -> App {
    app_with(
        AppArgs {
            headless: true,
            journal_dir: temp("journal"),
            ..AppArgs::default()
        },
        ClockMode::Fixed(Time::DEFAULT_FIXED_STEP),
    )
}

fn scene(world: &mut World) {
    world.spawn((
        Name::new("Floor"),
        Transform::from_xyz(0.0, -10.0, 0.0),
        Collider::rect(600.0, 20.0),
    ));
    world.spawn((
        Name::new("Slope"),
        Transform::from_xyz(-120.0, 60.0, 0.0)
            .with_rotation(Quat::from_xyzw(0.0, 0.0, 0.2, 0.98).normalize()),
        Collider::rect(200.0, 10.0),
    ));
    for i in 0..40u32 {
        let x = f64::from(i % 8) * 23.0 - 90.0 + f64::from(i / 8) * 3.0;
        let y = 120.0 + f64::from(i / 8) * 30.0;
        let tilt = Quat::from_xyzw(
            0.0,
            0.0,
            f32::from(u8::try_from(i % 5).unwrap_or(0)) * 0.07,
            1.0,
        )
        .normalize();
        let shape = if i % 3 == 0 {
            Collider::circle(9.0)
        } else {
            Collider::rect(18.0, 14.0)
        };
        world.spawn((
            Name::new(format!("Body{i}")),
            Transform::from_xyz(x, y, 0.0).with_rotation(tilt),
            shape,
            RigidBody::dynamic(),
            PhysicsMaterial {
                restitution: if i % 4 == 0 { 0.4 } else { 0.0 },
                friction: 0.3 + f64::from(i % 3) * 0.2,
                ..PhysicsMaterial::default()
            },
            Velocity {
                linear: DVec2::new(f64::from(i % 7) * 10.0 - 30.0, 0.0),
                angular: f64::from(i % 4) - 1.5,
            },
        ));
    }
}

fn fingerprint(world: &mut World) -> Vec<u64> {
    let mut bodies: Vec<(Entity, Vec<u64>)> = world
        .query::<(Entity, &Transform, &Velocity, &SleepState)>()
        .map(|(e, t, v, s)| {
            (
                e,
                vec![
                    t.translation.x.to_bits(),
                    t.translation.y.to_bits(),
                    u64::from(t.rotation.z.to_bits()),
                    u64::from(t.rotation.w.to_bits()),
                    v.linear.x.to_bits(),
                    v.linear.y.to_bits(),
                    v.angular.to_bits(),
                    u64::from(s.asleep),
                ],
            )
        })
        .collect();
    bodies.sort_by_key(|(e, _)| e.to_bits());
    bodies.into_iter().flat_map(|(_, bits)| bits).collect()
}

fn hash(bits: &[u64]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for word in bits {
        for byte in word.to_le_bytes() {
            h ^= u64::from(byte);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    }
    h
}

fn command(app: &mut App, method: &str, params: Json) -> Json {
    let world = app.world_mut();
    let registry = world.remove_resource::<CommandRegistry>().unwrap();
    let result = registry.execute(world, Source::Local, method, &params);
    world.insert_resource(registry);
    result.unwrap_or_else(|e| panic!("{method}: {e:?}"))
}

fn run(app: &mut App, frames: u32) -> usize {
    let mut events = 0;
    for _ in 0..frames {
        app.update();
        events += app
            .world()
            .resource::<CollisionEvents>()
            .map_or(0, |e| e.started.len() + e.ended.len());
    }
    events
}

#[test]
fn rollback_resimulates_bit_for_bit() {
    let mut app = headless();
    scene(app.world_mut());
    run(&mut app, 20);
    let saved = command(&mut app, "physics.snapshot", json!({ "name": "tick20" }));
    assert_eq!(saved["entities"], 42);

    let events_a = run(&mut app, 45);
    let middle = fingerprint(app.world_mut());
    let events_a = events_a + run(&mut app, 45);
    let end = fingerprint(app.world_mut());
    assert!(events_a > 20, "충분히 부딪혀야 의미가 있다: {events_a}");

    let restored = command(&mut app, "physics.restore", json!({ "name": "tick20" }));
    assert_eq!(restored["lost"], 0);
    let events_b = run(&mut app, 45);
    assert_eq!(fingerprint(app.world_mut()), middle, "45틱 뒤 같음");
    let events_b = events_b + run(&mut app, 45);
    assert_eq!(
        fingerprint(app.world_mut()),
        end,
        "90틱 뒤 비트 단위로 같음"
    );
    assert_eq!(events_a, events_b, "충돌 이벤트 수도 같음");

    let intruder = app.world_mut().spawn((
        Transform::from_xyz(0.0, 300.0, 0.0),
        Collider::circle(5.0),
        RigidBody::dynamic(),
    ));
    let report = command(&mut app, "physics.restore", json!({ "name": "tick20" }));
    assert_eq!(report["despawned"], 1);
    assert!(!app.world().contains(intruder));
}

#[test]
fn real_clock_session_replays_physics_bit_for_bit() {
    let dir = temp("session");
    let args = AppArgs {
        journal_dir: dir.clone(),
        ..AppArgs::default()
    };
    let mut live = app_with(args.clone(), ClockMode::Real);
    scene(live.world_mut());
    for frame in 0..50u64 {
        std::thread::sleep(std::time::Duration::from_micros(
            4_000 + (frame % 5) * 7_000,
        ));
        live.update();
    }
    let ticks = live.world().resource::<Time>().unwrap().fixed_tick();
    let recorded = fingerprint(live.world_mut());
    let journal = live
        .world()
        .resource::<engine_command::Journal>()
        .unwrap()
        .path()
        .unwrap()
        .to_path_buf();

    let mut replay = app_with(
        AppArgs {
            replay: Some(journal.clone()),
            ..args
        },
        ClockMode::Fixed(Time::DEFAULT_FIXED_STEP),
    );
    scene(replay.world_mut());
    for _ in 0..50 {
        replay.update();
    }
    assert_eq!(
        replay.world().resource::<Time>().unwrap().fixed_tick(),
        ticks,
        "같은 틱 수"
    );
    assert!(
        ticks != 50,
        "프레임 간격이 1/60초와 달라야 의미가 있다: {ticks}"
    );
    assert_eq!(
        fingerprint(replay.world_mut()),
        recorded,
        "{}",
        journal.display()
    );
}

/// 모든 OS의 CI에서 같아야 한다. 물리 계산을 바꿨으면 의도를 확인하고 갱신한다.
const GOLDEN: u64 = 0xd584_46bc_2a9f_c661;

#[test]
fn golden_hash_is_platform_independent() {
    let mut app = headless();
    scene(app.world_mut());
    run(&mut app, 300);
    let actual = hash(&fingerprint(app.world_mut()));
    assert_eq!(actual, GOLDEN, "새 값: 0x{actual:016x}");
}
