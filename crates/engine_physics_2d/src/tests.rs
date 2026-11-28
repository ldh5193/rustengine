use engine_app::{App, AppArgs, ClockMode};
use engine_command::{CommandRegistry, Source};
use engine_ecs::{Entity, Name};
use engine_time::Time;
use engine_transform::Transform;
use glam::{DVec2, Quat};
use serde_json::{Value as Json, json};

use crate::{Collider, CollisionEvents, PhysicsPlugin, PhysicsWorld, WorldShape};

fn app() -> App {
    let mut app = App::new();
    app.insert_resource(AppArgs {
        headless: true,
        journal_dir: std::env::temp_dir()
            .join(format!("rustengine-physics-{}", std::process::id())),
        ..AppArgs::default()
    })
    .set_clock(ClockMode::Fixed(Time::DEFAULT_FIXED_STEP))
    .add_plugins(engine_scene::ScenePlugin)
    .add_plugins(engine_command::CommandPlugin)
    .add_plugins(engine_transform::TransformPlugin)
    .add_plugins(engine_graphics::GraphicsPlugin)
    .add_plugins(PhysicsPlugin);
    app
}

fn spawn(app: &mut App, name: &str, x: f64, y: f64, collider: Collider) -> Entity {
    app.world_mut()
        .spawn((Name::new(name), Transform::from_xyz(x, y, 0.0), collider))
}

fn move_to(app: &mut App, entity: Entity, x: f64, y: f64) {
    let t = app.world_mut().get_mut::<Transform>(entity).unwrap();
    t.translation.x = x;
    t.translation.y = y;
}

type Pairs = Vec<(Entity, Entity)>;

fn events(app: &App) -> (Pairs, Pairs) {
    let e = app.world().resource::<CollisionEvents>().unwrap();
    (
        e.started.iter().map(|c| (c.a, c.b)).collect(),
        e.ended.clone(),
    )
}

fn command(app: &mut App, method: &str, params: Json) -> Json {
    let world = app.world_mut();
    let registry = world.remove_resource::<CommandRegistry>().unwrap();
    let result = registry.execute(world, Source::Local, method, &params);
    world.insert_resource(registry);
    result.unwrap_or_else(|e| panic!("{method}: {e:?}"))
}

#[test]
fn overlap_starts_once_and_ends_when_apart() {
    let mut app = app();
    let a = spawn(&mut app, "A", 0.0, 0.0, Collider::circle(5.0));
    let b = spawn(&mut app, "B", 20.0, 0.0, Collider::rect(10.0, 10.0));
    app.update();
    assert_eq!(events(&app), (vec![], vec![]));

    move_to(&mut app, b, 8.0, 0.0);
    app.update();
    assert_eq!(events(&app).0, [(a, b)], "닿기 시작");
    let touching: Vec<Entity> = app
        .world()
        .resource::<PhysicsWorld>()
        .unwrap()
        .touching(a)
        .map(|(o, _)| o)
        .collect();
    assert_eq!(touching, [b]);
    let contact = app.world().resource::<PhysicsWorld>().unwrap().contacts()[0];
    assert!((contact.normal - DVec2::X).length() < 1e-9, "a → b");
    assert!((contact.depth - 2.0).abs() < 1e-9);

    app.update();
    assert_eq!(
        events(&app),
        (vec![], vec![]),
        "닿아 있는 동안은 이벤트 없음"
    );

    move_to(&mut app, b, 30.0, 0.0);
    app.update();
    assert_eq!(events(&app).1, [(a, b)], "떨어짐");

    // 닿은 채로 한쪽이 지워져도 끝 이벤트가 온다
    move_to(&mut app, b, 0.0, 0.0);
    app.update();
    app.world_mut().despawn(b);
    app.update();
    assert_eq!(events(&app).1, [(a, b)]);
}

#[test]
fn layers_filter_pairs() {
    const PLAYER: u32 = 1;
    const ENEMY: u32 = 2;
    const BULLET: u32 = 4;
    let mut app = app();
    let enemy1 = spawn(
        &mut app,
        "E1",
        0.0,
        0.0,
        Collider::circle(5.0).layers(ENEMY, PLAYER | BULLET),
    );
    let _enemy2 = spawn(
        &mut app,
        "E2",
        3.0,
        0.0,
        Collider::circle(5.0).layers(ENEMY, PLAYER | BULLET),
    );
    let bullet = spawn(
        &mut app,
        "Shot",
        1.0,
        1.0,
        Collider::circle(1.0).layers(BULLET, ENEMY),
    );
    let other_bullet = spawn(
        &mut app,
        "Shot2",
        1.0,
        1.0,
        Collider::circle(1.0).layers(BULLET, ENEMY),
    );
    app.update();
    let (started, _) = events(&app);
    assert_eq!(started.len(), 4, "적끼리·총알끼리는 안 봄: {started:?}");
    assert!(started.contains(&(enemy1, bullet)));
    assert!(!started.contains(&(bullet, other_bullet)));
}

#[test]
fn rotation_scale_offset_and_children() {
    let mut app = app();
    // 90도 돌린 긴 막대 (가로 40, 세로 4) → 세로로 서 있다
    let bar = app.world_mut().spawn((
        Name::new("Bar"),
        Transform::from_xyz(0.0, 0.0, 0.0)
            .with_rotation(Quat::from_rotation_z(std::f32::consts::FRAC_PI_2)),
        Collider::rect(40.0, 4.0),
    ));
    let above = spawn(&mut app, "Above", 0.0, 18.0, Collider::circle(1.0));
    let side = spawn(&mut app, "Side", 10.0, 0.0, Collider::circle(1.0));
    // 부모를 따라가는 자식 콜라이더 (오프셋 + 부모 스케일 2)
    let parent = app.world_mut().spawn((
        Name::new("Parent"),
        Transform::from_xyz(100.0, 0.0, 0.0).with_scale(glam::Vec3::splat(2.0)),
    ));
    let child = app.world_mut().spawn((
        Name::new("Child"),
        Transform::from_xyz(5.0, 0.0, 0.0),
        Collider {
            offset: DVec2::new(1.0, 0.0),
            ..Collider::circle(1.0)
        },
    ));
    app.world_mut().set_parent(child, parent).unwrap();
    app.update(); // 전역 트랜스폼이 계산된다
    app.update();
    let physics = app.world().resource::<PhysicsWorld>().unwrap();
    let touching: Vec<Entity> = physics.touching(bar).map(|(o, _)| o).collect();
    assert_eq!(
        touching,
        [above],
        "세로 막대 위끝에만 닿음 ({side:?}는 아님)"
    );
    let body = physics.bodies().iter().find(|b| b.entity == child).unwrap();
    let WorldShape::Circle { center, radius } = body.shape else {
        panic!("{body:?}");
    };
    // 부모(100, 스케일 2) + 자식(5 → 10) + 오프셋(1 → 2), 반지름 1 → 2
    assert!(
        (center - DVec2::new(112.0, 0.0)).length() < 1e-6,
        "{center}"
    );
    assert!((radius - 2.0).abs() < 1e-6, "{radius}");
}

#[test]
fn commands_raycast_overlap_contacts_debug() {
    struct Seen(usize);
    let mut app = app();
    spawn(&mut app, "Wall", 50.0, 0.0, Collider::rect(10.0, 100.0));
    let ghost = spawn(
        &mut app,
        "Ghost",
        20.0,
        0.0,
        Collider::circle(3.0).layers(8, u32::MAX),
    );
    spawn(
        &mut app,
        "Probe",
        0.0,
        0.0,
        Collider::circle(1.0).layers(2, u32::MAX).sensor(),
    );
    app.update();

    let hit = command(
        &mut app,
        "physics.raycast",
        json!({ "x": 0, "y": 0, "dx": 1, "dy": 0, "mask": 1 }),
    );
    assert_eq!(hit["hit"]["name"], "Wall", "{hit}");
    assert!((hit["hit"]["distance"].as_f64().unwrap() - 45.0).abs() < 1e-9);
    assert_eq!(hit["hit"]["normal"], json!([-1.0, 0.0]));
    let hit = command(
        &mut app,
        "physics.raycast",
        json!({ "x": 0, "y": 0, "dx": 1, "dy": 0 }),
    );
    // 출발점이 센서 Probe 안이라 거리 0으로 Probe가 먼저 맞는다
    assert_eq!(hit["hit"]["name"], "Probe", "{hit}");
    let miss = command(
        &mut app,
        "physics.raycast",
        json!({ "x": 0, "y": 0, "dx": -1, "dy": 0, "mask": 1 }),
    );
    assert_eq!(miss["hit"], Json::Null);

    let found = command(
        &mut app,
        "physics.overlap",
        json!({ "x": 20, "y": 0, "r": 5 }),
    );
    assert_eq!(found["entities"][0]["entity"], ghost.to_string());

    let contacts = command(&mut app, "physics.contacts", json!({ "entity": "Ghost" }));
    assert_eq!(contacts["contacts"], json!([]));
    assert_eq!(contacts["body"]["layers"], 8);
    assert_eq!(contacts["bodies"], 3);

    let on = command(&mut app, "physics.debug", json!({ "colliders": true }));
    assert_eq!(on["colliders"], true);
    // 디버그 도형은 이번 프레임만 산다 → 렌더 단계에서 센다
    app.insert_resource(Seen(0)).add_systems(
        engine_app::Stage::Render,
        |w: &mut engine_ecs::World| {
            let n = w
                .resource::<engine_graphics::DebugDraw>()
                .map_or(0, engine_graphics::DebugDraw::len);
            w.insert_resource(Seen(n));
        },
    );
    app.update();
    let lines = app.world().resource::<Seen>().unwrap().0;
    assert_eq!(lines, 2 + 4, "원 2개(Ghost, Probe) + 상자 4변(Wall)");
}

#[test]
fn many_bodies_match_brute_force() {
    // 넓은 단계가 놓치는 쌍이 없는지: 무작위 원·상자 300개를 모든 쌍 검사와 비교
    let mut app = app();
    let mut rng = engine_app::Rng::new(3);
    let mut next = || {
        #[expect(clippy::cast_precision_loss, reason = "테스트 난수")]
        let r = (rng.next_u64() >> 11) as f64 / (1u64 << 53) as f64;
        r
    };
    for n in 0..300 {
        let (x, y) = (next() * 800.0 - 400.0, next() * 800.0 - 400.0);
        let collider = if n % 3 == 0 {
            Collider::rect(4.0 + next() * 30.0, 4.0 + next() * 30.0)
        } else {
            Collider::circle(2.0 + next() * 20.0)
        };
        #[expect(clippy::cast_possible_truncation, reason = "테스트 각도")]
        let angle = (next() * 6.0) as f32;
        app.world_mut().spawn((
            Transform::from_xyz(x, y, 0.0).with_rotation(Quat::from_rotation_z(angle)),
            collider,
        ));
    }
    // 아주 큰 바닥 하나 (격자 밖 처리)
    app.world_mut().spawn((
        Transform::from_xyz(0.0, -400.0, 0.0),
        Collider::rect(2000.0, 40.0),
    ));
    app.update();
    let physics = app.world().resource::<PhysicsWorld>().unwrap();
    let bodies = physics.bodies();
    let mut brute = Vec::new();
    for (i, a) in bodies.iter().enumerate() {
        for b in &bodies[i + 1..] {
            if crate::geometry::collide(&a.shape, &b.shape).is_some() {
                brute.push((a.entity, b.entity));
            }
        }
    }
    let found: Vec<(Entity, Entity)> = physics.contacts().iter().map(|c| (c.a, c.b)).collect();
    assert!(
        brute.len() > 50,
        "충분히 겹쳐야 의미가 있다: {}",
        brute.len()
    );
    assert_eq!(found, brute);
}

// ---------------------------------------------------------------- 강체 (A2)

mod bodies {
    use engine_ecs::{Entity, Name};
    use engine_transform::Transform;
    use glam::DVec2;

    use super::app;
    use crate::{Collider, PhysicsMaterial, PhysicsWorld, RigidBody, SleepState, Velocity};

    fn floor(app: &mut engine_app::App) -> Entity {
        // 윗면이 y = 0인 넓은 바닥 (RigidBody 없음 = 정적)
        app.world_mut().spawn((
            Name::new("Floor"),
            Transform::from_xyz(0.0, -10.0, 0.0),
            Collider::rect(2000.0, 20.0),
        ))
    }

    fn pos(app: &engine_app::App, e: Entity) -> DVec2 {
        app.world()
            .get::<Transform>(e)
            .unwrap()
            .translation
            .truncate()
    }

    fn run(app: &mut engine_app::App, frames: u32) {
        for _ in 0..frames {
            app.update();
        }
    }

    #[test]
    fn falling_box_lands_on_floor() {
        let mut app = app();
        floor(&mut app);
        let b = app.world_mut().spawn((
            Transform::from_xyz(0.0, 100.0, 0.0),
            Collider::rect(20.0, 20.0),
            RigidBody::dynamic(),
        ));
        run(&mut app, 120);
        let p = pos(&app, b);
        assert!((p.y - 10.0).abs() < 1.0, "바닥 위에 선다: {p}");
        assert!(p.x.abs() < 1e-3, "곧게 떨어진다: {p}");
    }

    /// 계획 A2 완료 기준: 상자 10개 쌓기가 10초 동안 무너지지 않고 잠든다.
    #[test]
    fn stack_of_ten_holds_and_sleeps() {
        let mut app = app();
        floor(&mut app);
        let boxes: Vec<Entity> = (0..10)
            .map(|i| {
                app.world_mut().spawn((
                    Transform::from_xyz(0.0, 10.0 + 20.0 * f64::from(i), 0.0),
                    Collider::rect(20.0, 20.0),
                    RigidBody::dynamic(),
                ))
            })
            .collect();
        run(&mut app, 600);
        for (i, &b) in boxes.iter().enumerate() {
            let p = pos(&app, b);
            #[expect(clippy::cast_precision_loss, reason = "테스트")]
            let expected = 10.0 + 20.0 * i as f64;
            assert!(p.x.abs() < 1.0, "{i}번 상자가 옆으로 밀림: {p}");
            // 접촉마다 여유(slop)만큼 파묻힐 수 있다 → 위로 갈수록 누적
            #[expect(clippy::cast_precision_loss, reason = "테스트")]
            let allowed = 0.3 * (i + 1) as f64 + 0.3;
            assert!(
                (p.y - expected).abs() < allowed,
                "{i}번 상자 높이 {p} (기대 {expected} ± {allowed})"
            );
            let angle = app.world().get::<Transform>(b).unwrap().angle_z();
            assert!(angle.abs() < 0.02, "{i}번 상자 기울어짐 {angle}");
        }
        let physics = app.world().resource::<PhysicsWorld>().unwrap();
        assert_eq!(physics.awake_bodies(), 0, "10초 뒤엔 모두 잠든다");
        assert!(app.world().get::<SleepState>(boxes[9]).unwrap().asleep);
    }

    /// 반발 계수 e로 높이 h에서 떨어뜨리면 e²·h까지 튀어 오른다.
    #[test]
    fn bounce_height_follows_restitution() {
        let mut app = app();
        let f = floor(&mut app);
        app.world_mut().insert(
            f,
            PhysicsMaterial {
                restitution: 0.8,
                ..PhysicsMaterial::default()
            },
        );
        let ball = app.world_mut().spawn((
            Transform::from_xyz(0.0, 205.0, 0.0),
            Collider::circle(5.0),
            RigidBody::dynamic(),
            PhysicsMaterial {
                restitution: 0.8,
                ..PhysicsMaterial::default()
            },
        ));
        let mut bounced = false;
        let mut peak: f64 = 0.0;
        for _ in 0..240 {
            app.update();
            let v = app.world().get::<Velocity>(ball).unwrap().linear.y;
            if v > 0.0 {
                bounced = true;
            }
            if bounced {
                peak = peak.max(pos(&app, ball).y - 5.0);
                if v < 0.0 {
                    break;
                }
            }
        }
        let expected = 0.8 * 0.8 * 200.0;
        assert!(bounced);
        assert!(
            (peak - expected).abs() < expected * 0.12,
            "튀어 오른 높이 {peak} (기대 {expected})"
        );
    }

    /// 마찰 μ로 미끄러지면 v²/(2μg)만큼 가서 선다.
    #[test]
    fn sliding_box_stops_by_friction() {
        let mut app = app();
        floor(&mut app);
        let b = app.world_mut().spawn((
            Transform::from_xyz(0.0, 10.0, 0.0),
            Collider::rect(20.0, 20.0),
            RigidBody {
                lock_rotation: true,
                ..RigidBody::dynamic()
            },
            Velocity {
                linear: DVec2::new(300.0, 0.0),
                angular: 0.0,
            },
        ));
        run(&mut app, 120);
        let expected = 300.0 * 300.0 / (2.0 * 0.5 * 980.0);
        let x = pos(&app, b).x;
        assert!(
            (x - expected).abs() < expected * 0.1,
            "미끄러진 거리 {x} (기대 {expected})"
        );
        assert!(app.world().get::<Velocity>(b).unwrap().linear.x.abs() < 1e-6);
    }

    /// 키네마틱은 속도대로 움직이고 밀리지 않으며, 위에 놓인 상자를 밀어 올린다.
    #[test]
    fn kinematic_platform_lifts_box() {
        let mut app = app();
        let platform = app.world_mut().spawn((
            Transform::from_xyz(0.0, 0.0, 0.0),
            Collider::rect(100.0, 10.0),
            RigidBody::kinematic(),
            Velocity {
                linear: DVec2::new(0.0, 30.0),
                angular: 0.0,
            },
        ));
        let b = app.world_mut().spawn((
            Transform::from_xyz(0.0, 15.0, 0.0),
            Collider::rect(20.0, 20.0),
            RigidBody::dynamic(),
        ));
        run(&mut app, 120);
        let p = pos(&app, platform);
        assert!((p.y - 60.0).abs() < 1e-3, "2초 × 30 = 60: {p}");
        let top = pos(&app, b).y;
        assert!((top - (p.y + 15.0)).abs() < 1.5, "상자는 발판 위에: {top}");
    }

    /// 잠든 상자 위에 다른 상자가 떨어지면 깨어서 함께 움직이고, 게임이 속도를 주면 깬다.
    #[test]
    fn sleeping_bodies_wake_on_impact_and_on_velocity() {
        let mut app = app();
        floor(&mut app);
        let low = app.world_mut().spawn((
            Transform::from_xyz(0.0, 10.0, 0.0),
            Collider::rect(20.0, 20.0),
            RigidBody::dynamic(),
        ));
        run(&mut app, 60);
        assert!(app.world().get::<SleepState>(low).unwrap().asleep);
        app.world_mut().spawn((
            Transform::from_xyz(0.0, 200.0, 0.0),
            Collider::rect(20.0, 20.0),
            RigidBody::dynamic(),
        ));
        let mut woke = false;
        for _ in 0..60 {
            app.update();
            woke |= !app.world().get::<SleepState>(low).unwrap().asleep;
        }
        assert!(woke, "떨어진 상자에 맞아 깸");
        run(&mut app, 120);
        assert!(
            app.world().get::<SleepState>(low).unwrap().asleep,
            "다시 잠듦"
        );
        app.world_mut().get_mut::<Velocity>(low).unwrap().linear.x = 50.0;
        app.update();
        assert!(
            !app.world().get::<SleepState>(low).unwrap().asleep,
            "속도를 주면 깸"
        );
        assert!(pos(&app, low).x > 0.0);
    }

    /// 엇갈려 쌓은 피라미드(15개)도 무너지지 않는다 (마찰·블록 해법).
    #[test]
    fn pyramid_holds() {
        let mut app = app();
        floor(&mut app);
        let mut boxes = Vec::new();
        for row in 0..5u32 {
            for col in 0..(5 - row) {
                let x = (f64::from(col) - f64::from(4 - row) * 0.5) * 21.0;
                let y = 10.0 + 20.0 * f64::from(row);
                boxes.push((
                    app.world_mut().spawn((
                        Transform::from_xyz(x, y, 0.0),
                        Collider::rect(20.0, 20.0),
                        RigidBody::dynamic(),
                    )),
                    DVec2::new(x, y),
                ));
            }
        }
        run(&mut app, 600);
        for (b, start) in boxes {
            let p = pos(&app, b);
            assert!(
                (p.x - start.x).abs() < 1.0 && (p.y - start.y).abs() < 2.0,
                "{start} → {p}"
            );
        }
    }

    /// 기울어진 채 떨어진 상자는 굴러서 면으로 눕고 잠든다.
    #[test]
    fn tilted_box_settles_flat() {
        let mut app = app();
        floor(&mut app);
        let b = app.world_mut().spawn((
            Transform::from_xyz(0.0, 60.0, 0.0).with_rotation(glam::Quat::from_rotation_z(0.5)),
            Collider::rect(30.0, 20.0),
            RigidBody::dynamic(),
        ));
        run(&mut app, 600);
        let t = *app.world().get::<Transform>(b).unwrap();
        let angle = f64::from(t.angle_z());
        let quarter = std::f64::consts::FRAC_PI_2;
        let off = (angle / quarter - (angle / quarter).round()).abs() * quarter;
        assert!(off < 0.02, "면으로 누움: 각도 {angle}");
        assert!(t.translation.y < 16.0, "바닥 위: {}", t.translation.y);
        assert!(app.world().get::<SleepState>(b).unwrap().asleep);
    }

    fn asleep(app: &engine_app::App, e: Entity) -> bool {
        app.world().get::<SleepState>(e).unwrap().asleep
    }

    fn crate_box(app: &mut engine_app::App, x: f64, y: f64) -> Entity {
        app.world_mut().spawn((
            Transform::from_xyz(x, y, 0.0),
            Collider::rect(20.0, 20.0),
            RigidBody::dynamic(),
        ))
    }

    /// 멈춰 있던 키네마틱 발판이 다시 움직이면 그 위에서 잠든 상자도 깨어 함께 올라간다.
    #[test]
    fn resuming_kinematic_platform_wakes_sleeping_box() {
        let mut app = app();
        let platform = app.world_mut().spawn((
            Transform::from_xyz(0.0, 0.0, 0.0),
            Collider::rect(100.0, 10.0),
            RigidBody::kinematic(),
        ));
        let b = crate_box(&mut app, 0.0, 15.0);
        run(&mut app, 120);
        assert!(asleep(&app, b), "멈춘 발판 위에서 잠듦");
        app.world_mut()
            .get_mut::<Velocity>(platform)
            .unwrap()
            .linear
            .y = 30.0;
        run(&mut app, 60);
        let p = pos(&app, platform);
        assert!((p.y - 30.0).abs() < 1e-3, "{p}");
        let top = pos(&app, b).y;
        assert!(
            (top - (p.y + 15.0)).abs() < 1.5,
            "상자가 발판을 뚫지 않고 위에: {top}"
        );
    }

    /// 움직이는 키네마틱이 잠든 더미를 민다 (뚫고 지나가지 않는다).
    #[test]
    fn kinematic_pusher_wakes_sleeping_stack() {
        let mut app = app();
        floor(&mut app);
        let low = crate_box(&mut app, 0.0, 10.0);
        let high = crate_box(&mut app, 0.0, 30.0);
        run(&mut app, 120);
        assert!(asleep(&app, low) && asleep(&app, high));
        app.world_mut().spawn((
            Transform::from_xyz(-40.0, 30.0, 0.0),
            Collider::rect(20.0, 60.0),
            RigidBody::kinematic(),
            Velocity {
                linear: DVec2::new(60.0, 0.0),
                angular: 0.0,
            },
        ));
        run(&mut app, 60);
        assert!(
            pos(&app, low).x > 20.0,
            "밀려남: {} / {}",
            pos(&app, low),
            pos(&app, high)
        );
    }

    /// 게임이 정적 콜라이더(문)를 잠든 상자 쪽으로 옮기면 상자가 깨어 밀려난다.
    #[test]
    fn moved_static_wakes_sleeping_box() {
        let mut app = app();
        floor(&mut app);
        let b = crate_box(&mut app, 0.0, 10.0);
        let door = app.world_mut().spawn((
            Transform::from_xyz(-100.0, 30.0, 0.0),
            Collider::rect(20.0, 60.0),
        ));
        run(&mut app, 120);
        assert!(asleep(&app, b));
        super::move_to(&mut app, door, -16.0, 30.0); // 4만큼 파고든다
        app.update();
        assert!(!asleep(&app, b), "문이 닿으면 깸");
        run(&mut app, 60);
        assert!(pos(&app, b).x > 3.0, "밀려남: {}", pos(&app, b));
    }

    /// 게임이 잠든 상자를 순간 이동시키면 깨어서 떨어진다 (공중에 떠 있지 않음).
    #[test]
    fn teleported_sleeping_body_falls() {
        let mut app = app();
        floor(&mut app);
        let b = crate_box(&mut app, 0.0, 10.0);
        run(&mut app, 120);
        assert!(asleep(&app, b));
        super::move_to(&mut app, b, 50.0, 100.0);
        run(&mut app, 30);
        let p = pos(&app, b);
        assert!(p.y < 95.0, "떨어짐: {p}");
        assert!((p.x - 50.0).abs() < 1e-6, "{p}");
    }

    /// 잠든 더미 아래 바닥을 지우면 더미가 깨어 떨어진다.
    #[test]
    fn despawned_floor_wakes_sleeping_stack() {
        let mut app = app();
        let f = floor(&mut app);
        let low = crate_box(&mut app, 0.0, 10.0);
        let high = crate_box(&mut app, 0.0, 30.0);
        run(&mut app, 120);
        assert!(asleep(&app, low) && asleep(&app, high));
        app.world_mut().despawn(f);
        run(&mut app, 30);
        assert!(
            pos(&app, low).y < 0.0,
            "아래 상자 떨어짐: {}",
            pos(&app, low)
        );
        assert!(
            pos(&app, high).y < 20.0,
            "위 상자 떨어짐: {}",
            pos(&app, high)
        );
    }

    /// 동적 부모는 자기 자식 콜라이더와 부딪히지 않는다 (접촉·이벤트 모두 없음).
    #[test]
    fn dynamic_parent_ignores_its_own_child_collider() {
        let mut app = app();
        let parent = app.world_mut().spawn((
            Name::new("Parent"),
            Transform::from_xyz(0.0, 0.0, 0.0),
            Collider::rect(20.0, 20.0),
            RigidBody {
                gravity_scale: 0.0,
                ..RigidBody::dynamic()
            },
        ));
        let child = app.world_mut().spawn((
            Name::new("Child"),
            Transform::from_xyz(5.0, 0.0, 0.0),
            Collider::circle(8.0),
        ));
        app.world_mut().set_parent(child, parent).unwrap();
        let mut events = 0;
        for _ in 0..60 {
            app.update();
            events += app
                .world()
                .resource::<crate::CollisionEvents>()
                .unwrap()
                .started
                .len();
        }
        let p = pos(&app, parent);
        assert!(p.length() < 1e-9, "자식에게 밀리지 않음: {p}");
        assert_eq!(events, 0, "부모-자식 쌍은 이벤트도 없음");
        let physics = app.world().resource::<PhysicsWorld>().unwrap();
        assert_eq!(physics.touching(parent).count(), 0);
    }
}
