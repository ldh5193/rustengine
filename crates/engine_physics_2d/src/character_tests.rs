use engine_app::{App, AppArgs, ClockMode};
use engine_ecs::{Entity, Name};
use engine_time::Time;
use engine_transform::Transform;
use glam::{DVec2, Quat};

use crate::{BodyKind, CharacterController2d, Collider, PhysicsPlugin, RigidBody, Velocity};

fn app() -> App {
    let mut app = App::new();
    app.insert_resource(AppArgs {
        headless: true,
        journal_dir: std::env::temp_dir()
            .join(format!("rustengine-character-{}", std::process::id())),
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

fn block(app: &mut App, at: (f64, f64), size: (f64, f64), degrees: f32) -> Entity {
    let mut transform = Transform::from_xyz(at.0, at.1, 0.0);
    transform.rotation = Quat::from_rotation_z(degrees.to_radians());
    app.world_mut().spawn((
        Name::new("Block"),
        transform,
        Collider::rect(size.0, size.1),
    ))
}

fn hero(app: &mut App, x: f64, y: f64) -> Entity {
    app.world_mut().spawn((
        Name::new("Hero"),
        Transform::from_xyz(x, y, 0.0),
        Collider::capsule(10.0, 24.0),
        CharacterController2d::default(),
    ))
}

fn run(app: &mut App, hero: Entity, frames: u32, vx: f64) {
    for _ in 0..frames {
        if let Some(c) = app.world_mut().get_mut::<CharacterController2d>(hero) {
            c.velocity.x = vx;
        }
        app.update();
    }
}

fn at(app: &App, e: Entity) -> DVec2 {
    app.world()
        .get::<Transform>(e)
        .map_or(DVec2::ZERO, |t| t.translation.truncate())
}

fn controller(app: &App, e: Entity) -> CharacterController2d {
    app.world()
        .get::<CharacterController2d>(e)
        .cloned()
        .unwrap_or_default()
}

#[test]
fn lands_walks_up_a_gentle_slope_and_is_stopped_by_a_steep_one() {
    let mut app = app();
    block(&mut app, (0.0, -10.0), (1000.0, 20.0), 0.0);
    let h = hero(&mut app, 0.0, 40.0);
    run(&mut app, h, 60, 0.0);
    let c = controller(&app, h);
    assert!(c.grounded(), "착지");
    assert!(
        (at(&app, h).y - 12.0).abs() < 0.05,
        "바닥 위 (캡슐 반 높이 12): {}",
        at(&app, h)
    );

    // 30° 경사: 왼쪽 아래 모서리를 바닥에 묻은 긴 판
    block(&mut app, (120.0, 20.0), (160.0, 20.0), 30.0);
    let start = at(&app, h);
    let mut airborne = 0;
    for _ in 0..150 {
        run(&mut app, h, 1, 60.0);
        if !controller(&app, h).grounded() {
            airborne += 1;
        }
    }
    let climbed = at(&app, h);
    assert!(
        climbed.y > start.y + 30.0,
        "경사를 올라감: {start} → {climbed}"
    );
    assert!(
        airborne <= 2,
        "오르는 동안 바닥 판정 유지 (공중 {airborne}틱)"
    );

    let mut app = self::app();
    block(&mut app, (0.0, -10.0), (1000.0, 20.0), 0.0);
    block(&mut app, (80.0, 20.0), (160.0, 20.0), 70.0);
    let h = hero(&mut app, 0.0, 12.0);
    run(&mut app, h, 120, 60.0);
    let c = controller(&app, h);
    assert!(
        at(&app, h).y < 20.0,
        "70° 경사는 오르지 못한다: {}",
        at(&app, h)
    );
    assert!(
        c.state.on_wall && c.velocity.x.abs() < 60.0,
        "벽 판정과 막힌 속도: {c:?}"
    );
}

#[test]
fn one_way_platform_lets_jumps_through_and_holds_from_above() {
    let mut app = app();
    block(&mut app, (0.0, -10.0), (1000.0, 20.0), 0.0);
    let platform = app.world_mut().spawn((
        Name::new("Ledge"),
        Transform::from_xyz(0.0, 50.0, 0.0),
        Collider::rect(80.0, 8.0).one_way(),
    ));
    let h = hero(&mut app, 0.0, 12.0);
    run(&mut app, h, 2, 0.0);
    if let Some(c) = app.world_mut().get_mut::<CharacterController2d>(h) {
        c.jump(420.0);
    }
    let mut highest = 0.0_f64;
    for _ in 0..90 {
        run(&mut app, h, 1, 0.0);
        highest = highest.max(at(&app, h).y);
    }
    let c = controller(&app, h);
    assert!(highest > 66.0, "아래에서 뚫고 올라감: 최고 {highest}");
    assert_eq!(c.state.ground, Some(platform), "발판 위에 섰다: {c:?}");
    assert!(
        (at(&app, h).y - 66.0).abs() < 0.05,
        "발판 윗면 54 + 12: {}",
        at(&app, h)
    );
}

#[test]
fn moving_platform_carries_the_character() {
    let mut app = app();
    app.world_mut().spawn((
        Name::new("Lift"),
        Transform::from_xyz(0.0, 0.0, 0.0),
        Collider::rect(200.0, 10.0),
        RigidBody {
            kind: BodyKind::Kinematic,
            ..RigidBody::default()
        },
        Velocity {
            linear: DVec2::new(30.0, 0.0),
            angular: 0.0,
        },
    ));
    let h = hero(&mut app, 0.0, 17.0);
    run(&mut app, h, 10, 0.0);
    let before = at(&app, h);
    run(&mut app, h, 60, 0.0);
    let after = at(&app, h);
    assert!(controller(&app, h).grounded());
    assert!(
        (after.x - before.x - 30.0).abs() < 1.0,
        "1초에 발판 속도 30만큼: {before} → {after}"
    );
}
