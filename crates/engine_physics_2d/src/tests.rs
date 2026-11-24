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
