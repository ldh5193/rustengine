use engine_app::{App, AppArgs, ClockMode};
use engine_ecs::{Entity, Name};
use engine_time::Time;
use engine_transform::Transform;
use glam::DVec2;

use crate::{Collider, Joint2d, JointKind, PhysicsPlugin, RigidBody, Velocity};

fn app() -> App {
    let mut app = App::new();
    app.insert_resource(AppArgs {
        headless: true,
        journal_dir: std::env::temp_dir().join(format!("rustengine-joints-{}", std::process::id())),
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

fn step(app: &mut App, frames: u32) {
    for _ in 0..frames {
        app.update();
    }
}

fn at(app: &App, e: Entity) -> DVec2 {
    app.world()
        .get::<Transform>(e)
        .map_or(DVec2::ZERO, |t| t.translation.truncate())
}

fn ground(app: &mut App) {
    app.world_mut().spawn((
        Name::new("Floor"),
        Transform::from_xyz(0.0, -10.0, 0.0),
        Collider::rect(2000.0, 20.0),
    ));
}

#[test]
fn polygon_falls_and_rests_on_its_flat_side() {
    let mut app = app();
    ground(&mut app);
    let tri = app.world_mut().spawn((
        Transform::from_xyz(0.0, 60.0, 0.0),
        Collider::polygon(&[
            DVec2::new(-20.0, -10.0),
            DVec2::new(20.0, -10.0),
            DVec2::new(0.0, 20.0),
        ]),
        RigidBody::dynamic(),
    ));
    step(&mut app, 180);
    let p = at(&app, tri);
    let v = app
        .world()
        .get::<Velocity>(tri)
        .map_or(DVec2::ONE, |v| v.linear);
    assert!(
        (p.y - 10.0).abs() < 0.6 && v.length() < 1.0,
        "밑변으로 바닥에: {p}, 속도 {v}"
    );
}

#[test]
fn distance_rope_revolute_and_spring_joints_hold_their_shape() {
    let mut app = app();
    let bob = app.world_mut().spawn((
        Name::new("Bob"),
        Transform::from_xyz(60.0, 0.0, 0.0),
        Collider::circle(5.0),
        RigidBody::dynamic(),
        Joint2d::new(
            "",
            JointKind::Distance { length: 0.0 },
            DVec2::ZERO,
            DVec2::ZERO,
        ),
    ));
    let slack = app.world_mut().spawn((
        Transform::from_xyz(300.0, 0.0, 0.0),
        Collider::circle(5.0),
        RigidBody::dynamic(),
        Joint2d::new(
            "",
            JointKind::Rope { length: 80.0 },
            DVec2::ZERO,
            DVec2::new(300.0, 40.0),
        ),
    ));
    let first = app.world_mut().spawn((
        Name::new("Link0"),
        Transform::from_xyz(-200.0, 0.0, 0.0),
        Collider::rect(20.0, 4.0),
        RigidBody::dynamic(),
        Joint2d::new(
            "",
            JointKind::Revolute,
            DVec2::new(-10.0, 0.0),
            DVec2::new(-210.0, 0.0),
        ),
    ));
    let second = app.world_mut().spawn((
        Name::new("Link1"),
        Transform::from_xyz(-180.0, 0.0, 0.0),
        Collider::rect(20.0, 4.0),
        RigidBody::dynamic(),
        Joint2d::new(
            "Link0",
            JointKind::Revolute,
            DVec2::new(-10.0, 0.0),
            DVec2::new(10.0, 0.0),
        ),
    ));
    let mut worst = 0.0_f64;
    let mut slack_min = f64::MAX;
    for _ in 0..240 {
        step(&mut app, 1);
        worst = worst.max(((at(&app, bob)).length() - 60.0).abs());
        slack_min = slack_min.min((at(&app, slack) - DVec2::new(300.0, 40.0)).length());
    }
    assert!(
        worst < 1.2,
        "막대 관절 길이 60 유지 (2% 안): 최대 오차 {worst}"
    );
    assert!(
        at(&app, bob).y < -20.0,
        "진자는 흔들려 내려온다: {}",
        at(&app, bob)
    );
    let rope = (at(&app, slack) - DVec2::new(300.0, 40.0)).length();
    assert!(
        rope < 80.5 && slack_min < 79.0,
        "밧줄은 80보다 멀어지지 않지만 짧아질 수는 있다: 지금 {rope}, 최소 {slack_min}"
    );
    let pin = |e: Entity, local: DVec2| {
        let t = app.world().get::<Transform>(e).copied().unwrap_or_default();
        t.translation.truncate() + (t.rotation.as_dquat() * local.extend(0.0)).truncate()
    };
    let gap = (pin(second, DVec2::new(-10.0, 0.0)) - pin(first, DVec2::new(10.0, 0.0))).length();
    let anchor = (pin(first, DVec2::new(-10.0, 0.0)) - DVec2::new(-210.0, 0.0)).length();
    assert!(
        gap < 2.0 && anchor < 2.0,
        "핀 관절은 이음매를 붙잡는다: {gap}, {anchor}"
    );
}

#[test]
fn spring_joint_settles_near_its_rest_length() {
    let mut app = app();
    let spring = app.world_mut().spawn((
        Transform::from_xyz(600.0, -30.0, 0.0),
        Collider::circle(5.0),
        RigidBody {
            linear_damping: 0.5,
            ..RigidBody::dynamic()
        },
        Joint2d::new(
            "",
            JointKind::Spring {
                length: 30.0,
                frequency: 2.0,
                damping: 0.7,
            },
            DVec2::ZERO,
            DVec2::new(600.0, 0.0),
        ),
    ));
    step(&mut app, 240);
    let rest = (at(&app, spring) - DVec2::new(600.0, 0.0)).length();
    assert!(
        rest > 30.0 && rest < 120.0,
        "용수철은 쉬는 길이 근처에서 무게만큼 늘어나 멈춘다: {rest}"
    );
}

#[test]
fn bullets_stop_at_thin_walls_that_normal_bodies_tunnel_through() {
    let mut app = app();
    app.world_mut().spawn((
        Name::new("Wall"),
        Transform::from_xyz(250.0, 0.0, 0.0),
        Collider::rect(2.0, 200.0),
    ));
    let shoot = |app: &mut App, y: f64, bullet: bool| {
        app.world_mut().spawn((
            Transform::from_xyz(0.0, y, 0.0),
            Collider::circle(2.0),
            RigidBody {
                gravity_scale: 0.0,
                bullet,
                ..RigidBody::dynamic()
            },
            Velocity {
                linear: DVec2::new(6000.0, 0.0),
                angular: 0.0,
            },
        ))
    };
    let fast = shoot(&mut app, 40.0, true);
    let plain = shoot(&mut app, -40.0, false);
    step(&mut app, 20);
    assert!(
        at(&app, fast).x < 250.0,
        "총알은 벽 앞에서 튕긴다: {}",
        at(&app, fast)
    );
    assert!(
        at(&app, plain).x > 250.0,
        "보통 강체는 한 틱에 100이라 얇은 벽을 지나친다: {}",
        at(&app, plain)
    );
}
