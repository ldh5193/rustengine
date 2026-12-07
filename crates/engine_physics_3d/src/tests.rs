use engine_app::{App, AppArgs, ClockMode};
use engine_command::{CommandRegistry, Source};
use engine_ecs::{Entity, Name};
use engine_time::Time;
use engine_transform::Transform;
use glam::{DVec3, Vec3};
use serde_json::{Value as Json, json};

use crate::{
    Collider3d, CollisionEvents3d, Physics3dPlugin, PhysicsMaterial3d, PhysicsWorld3d, RigidBody3d,
    Velocity3d,
};

fn app() -> App {
    let mut app = App::new();
    app.insert_resource(AppArgs {
        headless: true,
        journal_dir: std::env::temp_dir()
            .join(format!("rustengine-physics3d-{}", std::process::id())),
        ..AppArgs::default()
    })
    .set_clock(ClockMode::Fixed(Time::DEFAULT_FIXED_STEP))
    .add_plugins(engine_scene::ScenePlugin)
    .add_plugins(engine_command::CommandPlugin)
    .add_plugins(engine_transform::TransformPlugin)
    .add_plugins(engine_graphics::GraphicsPlugin)
    .add_plugins(Physics3dPlugin);
    app
}

fn ground(app: &mut App) -> Entity {
    app.world_mut().spawn((
        Name::new("Ground"),
        Transform::from_xyz(0.0, -0.5, 0.0),
        Collider3d::cuboid(40.0, 1.0, 40.0),
    ))
}

fn ball(app: &mut App, name: &str, at: DVec3, radius: f32) -> Entity {
    app.world_mut().spawn((
        Name::new(name),
        Transform::from_translation(at),
        Collider3d::ball(radius),
        RigidBody3d::dynamic(),
    ))
}

fn crate_box(app: &mut App, name: &str, at: DVec3) -> Entity {
    app.world_mut().spawn((
        Name::new(name),
        Transform::from_translation(at),
        Collider3d::cuboid(1.0, 1.0, 1.0),
        RigidBody3d::dynamic(),
        PhysicsMaterial3d {
            friction: 0.7,
            ..PhysicsMaterial3d::default()
        },
    ))
}

fn pos(app: &App, entity: Entity) -> DVec3 {
    app.world().get::<Transform>(entity).unwrap().translation
}

fn step(app: &mut App, frames: u32) {
    for _ in 0..frames {
        app.update();
    }
}

fn command(app: &mut App, method: &str, params: Json) -> Json {
    let world = app.world_mut();
    let registry = world.remove_resource::<CommandRegistry>().unwrap();
    let result = registry.execute(world, Source::Local, method, &params);
    world.insert_resource(registry);
    result.unwrap_or_else(|e| panic!("{method}: {e:?}"))
}

fn tower(app: &mut App) -> Vec<Entity> {
    (0..10)
        .map(|i| {
            crate_box(
                app,
                &format!("Box{i}"),
                DVec3::new(0.0, 0.5 + f64::from(i) * 1.01, 0.0),
            )
        })
        .collect()
}

#[test]
fn ball_falls_and_rests_on_ground() {
    let mut app = app();
    ground(&mut app);
    let b = ball(&mut app, "Ball", DVec3::new(0.0, 5.0, 0.0), 0.5);
    step(&mut app, 270);
    let y = pos(&app, b).y;
    assert!((y - 0.5).abs() < 0.02, "바닥 위에 멈춤: {y}");
    let physics = app.world().resource::<PhysicsWorld3d>().unwrap();
    assert!(physics.is_sleeping(b), "멈추면 잠든다");
    assert_eq!(physics.touching(b).count(), 1);
}

#[test]
fn falling_ball_reports_impact_speed() {
    let mut app = app();
    let g = ground(&mut app);
    let b = ball(&mut app, "Ball", DVec3::new(0.0, 1.75, 0.0), 0.5);
    let mut impact = None;
    for _ in 0..90 {
        app.update();
        let events = app.world().resource::<CollisionEvents3d>().unwrap();
        if let Some((other, hit)) = events.started_with(b).next() {
            impact = Some((other, hit.impact_speed));
            break;
        }
    }
    let (other, speed) = impact.expect("바닥에 닿는 이벤트");
    assert_eq!(other, g);
    assert!((speed - 4.95).abs() < 0.4, "부딪힌 속도 {speed}");
}

#[test]
fn ten_box_tower_stands_still() {
    let mut app = app();
    ground(&mut app);
    let boxes = tower(&mut app);
    step(&mut app, 30);
    let start = pos(&app, boxes[9]);
    step(&mut app, 180);
    let end = pos(&app, boxes[9]);
    let drift = (end - start).length();
    assert!(drift < 0.02, "맨 위 상자가 3초에 {drift} m 움직임");
    assert!(end.y > 9.0, "탑 높이 {}", end.y);
}

#[test]
fn thrown_ball_knocks_tower_over() {
    let mut app = app();
    ground(&mut app);
    let boxes = tower(&mut app);
    step(&mut app, 30);
    app.world_mut().spawn((
        Name::new("Shot"),
        Transform::from_xyz(-8.0, 6.0, 0.0),
        Collider3d::ball(0.4),
        RigidBody3d::dynamic().with_ccd(),
        PhysicsMaterial3d {
            density: 20.0,
            ..PhysicsMaterial3d::default()
        },
        Velocity3d {
            linear: Vec3::new(18.0, 1.5, 0.0),
            angular: Vec3::ZERO,
        },
    ));
    step(&mut app, 180);
    let top = pos(&app, boxes[9]);
    assert!(top.y < 5.0, "맨 위 상자가 떨어짐: {top}");
}

#[test]
fn sensor_reports_overlap_without_pushing() {
    let mut app = app();
    ground(&mut app);
    let zone = app.world_mut().spawn((
        Name::new("Zone"),
        Transform::from_xyz(0.0, 2.0, 0.0),
        Collider3d::cuboid(2.0, 1.0, 2.0).sensor(),
    ));
    let b = ball(&mut app, "Ball", DVec3::new(0.0, 4.0, 0.0), 0.3);
    let (mut started, mut ended) = (0, 0);
    for _ in 0..120 {
        app.update();
        let events = app.world().resource::<CollisionEvents3d>().unwrap();
        started += events
            .started
            .iter()
            .filter(|c| c.sensor && c.other(zone) == Some(b))
            .count();
        ended += events
            .ended
            .iter()
            .filter(|(x, y)| (*x, *y) == (zone, b) || (*x, *y) == (b, zone))
            .count();
    }
    assert_eq!((started, ended), (1, 1), "센서를 지나감");
    assert!((pos(&app, b).y - 0.3).abs() < 0.03, "센서는 밀지 않는다");
}

#[test]
fn layers_let_bodies_pass_through() {
    let mut app = app();
    app.world_mut().spawn((
        Transform::from_xyz(0.0, -0.5, 0.0),
        Collider3d::cuboid(40.0, 1.0, 40.0).layers(0b01, 0b01),
    ));
    let ghost = app.world_mut().spawn((
        Transform::from_xyz(0.0, 2.0, 0.0),
        Collider3d::ball(0.5).layers(0b10, 0b10),
        RigidBody3d::dynamic(),
    ));
    step(&mut app, 90);
    assert!(pos(&app, ghost).y < -1.0, "레이어가 달라 바닥을 통과");
}

#[test]
fn raycast_and_overlap_find_nearest() {
    let mut app = app();
    let g = ground(&mut app);
    let b = crate_box(&mut app, "Box", DVec3::new(3.0, 0.5, 0.0));
    step(&mut app, 2);
    let physics = app.world().resource::<PhysicsWorld3d>().unwrap();
    let down = physics
        .raycast(DVec3::new(0.0, 10.0, 0.0), Vec3::NEG_Y, 100.0, u32::MAX)
        .unwrap();
    assert_eq!(down.entity, g);
    assert!((down.distance - 10.0).abs() < 1e-3);
    assert!((down.normal - Vec3::Y).length() < 1e-3);
    let side = physics
        .raycast(DVec3::new(0.0, 0.5, 0.0), Vec3::X, 100.0, u32::MAX)
        .unwrap();
    assert_eq!(side.entity, b);
    assert!((side.distance - 2.5).abs() < 1e-2, "{}", side.distance);
    let near = physics.overlap_sphere(DVec3::new(3.0, 1.2, 0.0), 0.5, u32::MAX);
    assert_eq!(near, vec![b]);
    let hit = command(
        &mut app,
        "physics3d.raycast",
        json!({ "x": 0.0, "y": 0.5, "z": 0.0, "dx": 1.0, "dy": 0.0, "dz": 0.0 }),
    );
    assert_eq!(hit["hit"]["name"], "Box");
    let contacts = command(&mut app, "physics3d.contacts", json!({ "entity": "Box" }));
    assert_eq!(contacts["body"]["kind"], "Dynamic");
    assert!(contacts["body"]["mass"].as_f64().unwrap() > 0.9);
    assert_eq!(contacts["contacts"][0]["a_name"], "Ground");
}

#[test]
fn kinematic_moves_by_velocity_and_pushes() {
    let mut app = app();
    ground(&mut app);
    let pusher = app.world_mut().spawn((
        Transform::from_xyz(-3.0, 0.5, 0.0),
        Collider3d::cuboid(1.0, 1.0, 1.0),
        RigidBody3d::kinematic(),
        Velocity3d {
            linear: Vec3::new(2.0, 0.0, 0.0),
            angular: Vec3::ZERO,
        },
    ));
    let target = crate_box(&mut app, "Box", DVec3::new(0.0, 0.5, 0.0));
    step(&mut app, 120);
    assert!((pos(&app, pusher).x - 1.0).abs() < 0.05, "2 m/s × 2 s");
    assert!(pos(&app, target).x > 1.2, "밀림: {}", pos(&app, target).x);
}

#[test]
fn outside_changes_to_transform_and_velocity_apply() {
    let mut app = app();
    ground(&mut app);
    let b = ball(&mut app, "Ball", DVec3::new(0.0, 0.5, 0.0), 0.5);
    step(&mut app, 30);
    app.world_mut().get_mut::<Transform>(b).unwrap().translation = DVec3::new(5.0, 0.5, 5.0);
    step(&mut app, 1);
    assert!((pos(&app, b) - DVec3::new(5.0, 0.5, 5.0)).length() < 0.05);
    app.world_mut().get_mut::<Velocity3d>(b).unwrap().linear = Vec3::new(0.0, 6.0, 0.0);
    step(&mut app, 20);
    assert!(pos(&app, b).y > 1.8, "던져 올림: {}", pos(&app, b).y);
}

#[test]
fn despawn_and_shape_change_update_rapier() {
    let mut app = app();
    ground(&mut app);
    let b = ball(&mut app, "Ball", DVec3::new(0.0, 0.5, 0.0), 0.5);
    step(&mut app, 60);
    *app.world_mut().get_mut::<Collider3d>(b).unwrap() = Collider3d::ball(1.0);
    step(&mut app, 60);
    assert!((pos(&app, b).y - 1.0).abs() < 0.05, "{}", pos(&app, b).y);
    app.world_mut().despawn(b);
    step(&mut app, 1);
    assert_eq!(
        app.world()
            .resource::<PhysicsWorld3d>()
            .unwrap()
            .body_count(),
        1
    );
}

#[test]
fn snapshot_restore_replays_bit_identically() {
    let mut app = app();
    ground(&mut app);
    let boxes = tower(&mut app);
    step(&mut app, 20);
    app.world_mut().spawn((
        Name::new("Shot"),
        Transform::from_xyz(-6.0, 4.0, 0.3),
        Collider3d::ball(0.4),
        RigidBody3d::dynamic(),
        PhysicsMaterial3d {
            density: 20.0,
            ..PhysicsMaterial3d::default()
        },
        Velocity3d {
            linear: Vec3::new(14.0, 2.0, 0.0),
            angular: Vec3::ZERO,
        },
    ));
    step(&mut app, 5);
    command(&mut app, "physics3d.snapshot", json!({ "name": "a" }));
    let record = |app: &mut App| -> Vec<u64> {
        let mut out = Vec::new();
        for _ in 0..120 {
            app.update();
            for &b in &boxes {
                let t = app.world().get::<Transform>(b).unwrap();
                out.extend([
                    t.translation.x.to_bits(),
                    t.translation.y.to_bits(),
                    t.translation.z.to_bits(),
                    u64::from(t.rotation.x.to_bits()),
                    u64::from(t.rotation.w.to_bits()),
                ]);
            }
        }
        out
    };
    let first = record(&mut app);
    let restored = command(&mut app, "physics3d.restore", json!({ "name": "a" }));
    assert_eq!(restored["lost"], 0, "{restored}");
    let second = record(&mut app);
    let moved = first[first.len() - 5..] != first[..5];
    assert!(moved, "탑이 움직였어야 비교가 의미 있다");
    assert!(first == second, "복원 후 재진행이 비트 단위로 같아야 한다");
}

fn started(app: &App) -> Vec<(Entity, Entity)> {
    app.world()
        .resource::<CollisionEvents3d>()
        .unwrap()
        .started
        .iter()
        .map(|c| (c.a, c.b))
        .collect()
}

#[test]
fn dynamic_parent_ignores_its_own_child_collider() {
    let mut app = app();
    let parent = app.world_mut().spawn((
        Name::new("Parent"),
        Transform::from_xyz(0.0, 5.0, 0.0),
        Collider3d::cuboid(1.0, 1.0, 1.0),
        RigidBody3d {
            gravity_scale: 0.0,
            ..RigidBody3d::dynamic()
        },
    ));
    let child = app.world_mut().spawn((
        Name::new("Child"),
        Transform::from_xyz(0.3, 0.0, 0.0),
        Collider3d::ball(0.5),
    ));
    app.world_mut().set_parent(child, parent).unwrap();
    let mut events = Vec::new();
    for _ in 0..60 {
        app.update();
        events.extend(started(&app));
    }
    let p = pos(&app, parent);
    assert!(
        (p - DVec3::new(0.0, 5.0, 0.0)).length() < 1e-4,
        "자식에게 밀리지 않음: {p}"
    );
    assert!(
        events.is_empty(),
        "부모-자식 쌍은 이벤트도 없음: {events:?}"
    );
    let physics = app.world().resource::<PhysicsWorld3d>().unwrap();
    assert_eq!(physics.touching(parent).count(), 0);
}

#[test]
fn teleported_child_collider_does_not_launch_neighbours() {
    let mut app = app();
    ground(&mut app);
    let holder = app
        .world_mut()
        .spawn((Name::new("Holder"), Transform::from_xyz(0.0, 0.0, 0.0)));
    let platform = app.world_mut().spawn((
        Name::new("Platform"),
        Transform::from_xyz(0.0, 1.0, 0.0),
        Collider3d::cuboid(2.0, 0.2, 2.0),
    ));
    app.world_mut().set_parent(platform, holder).unwrap();
    let b = crate_box(&mut app, "Box", DVec3::new(0.0, 1.6, 0.0));
    step(&mut app, 60);
    assert!(
        (pos(&app, b).y - 1.6).abs() < 0.05,
        "발판 위: {}",
        pos(&app, b)
    );
    app.world_mut()
        .get_mut::<Transform>(holder)
        .unwrap()
        .translation
        .y = 5.0;
    let mut fastest: f32 = 0.0;
    for _ in 0..60 {
        app.update();
        let v = app.world().get::<Velocity3d>(b).unwrap().linear;
        fastest = fastest.max(v.y).max(Vec3::new(v.x, 0.0, v.z).length());
    }
    assert!(fastest < 1.0, "튕겨 나감: {fastest} m/s");
    assert!(
        pos(&app, b).y < 1.0,
        "받침이 사라져 바닥까지 떨어짐: {}",
        pos(&app, b)
    );
}

#[test]
fn kinematic_pairs_report_contacts() {
    let mut app = app();
    let g = ground(&mut app);
    let k1 = app.world_mut().spawn((
        Name::new("K1"),
        Transform::from_xyz(0.0, 0.4, 0.0),
        Collider3d::cuboid(1.0, 1.0, 1.0),
        RigidBody3d::kinematic(),
    ));
    let k2 = app.world_mut().spawn((
        Name::new("K2"),
        Transform::from_xyz(0.8, 0.4, 0.0),
        Collider3d::cuboid(1.0, 1.0, 1.0),
        RigidBody3d::kinematic(),
    ));
    let mut events = Vec::new();
    for _ in 0..3 {
        app.update();
        events.extend(started(&app));
    }
    assert!(events.contains(&(g, k1)), "키네마틱-정적: {events:?}");
    assert!(events.contains(&(k1, k2)), "키네마틱-키네마틱: {events:?}");
    let physics = app.world().resource::<PhysicsWorld3d>().unwrap();
    let touching: Vec<Entity> = physics.touching(k1).map(|(o, _)| o).collect();
    assert!(
        touching.contains(&g) && touching.contains(&k2),
        "{touching:?}"
    );
    step(&mut app, 30);
    assert!((pos(&app, k1) - DVec3::new(0.0, 0.4, 0.0)).length() < 1e-6);
    assert!((pos(&app, k2) - DVec3::new(0.8, 0.4, 0.0)).length() < 1e-6);
}

fn walker(app: &mut App, at: DVec3) -> Entity {
    app.world_mut().spawn((
        Name::new("Walker"),
        Transform::from_translation(at),
        Collider3d {
            offset: Vec3::new(0.0, 0.86, 0.0),
            ..Collider3d::capsule(1.7, 0.3)
        },
        crate::CharacterController3d::default(),
    ))
}

fn walk(app: &mut App, who: Entity, velocity: Vec3, ticks: u32) -> DVec3 {
    for _ in 0..ticks {
        if let Some(c) = app.world_mut().get_mut::<crate::CharacterController3d>(who) {
            c.velocity.x = velocity.x;
            c.velocity.z = velocity.z;
        }
        if let Some(t) = app.world_mut().get_mut::<Transform>(who) {
            let face = glam::Quat::from_rotation_y(f32::atan2(velocity.x, velocity.z));
            t.rotation = t.rotation.slerp(face, 0.25);
        }
        app.update();
    }
    app.world()
        .get::<Transform>(who)
        .map_or(DVec3::ZERO, |t| t.translation)
}

#[test]
fn character_walks_on_box_and_trimesh_floors() {
    for (trimesh, child) in [(false, false), (true, false), (true, true)] {
        let mut app = app();
        if trimesh {
            let floor = app.world_mut().spawn((
                Name::new("Floor"),
                Transform::default(),
                Collider3d {
                    shape: crate::Shape3d::TriMesh {
                        vertices: vec![
                            Vec3::new(-20.0, 0.0, 20.0),
                            Vec3::new(20.0, 0.0, 20.0),
                            Vec3::new(20.0, 0.0, -20.0),
                            Vec3::new(-20.0, 0.0, -20.0),
                        ],
                        indices: vec![0, 1, 2, 0, 2, 3],
                    },
                    ..Collider3d::default()
                },
            ));
            if child {
                let parent = app
                    .world_mut()
                    .spawn((Name::new("Level"), Transform::default()));
                let _ = app.world_mut().set_parent(floor, parent);
            }
        } else {
            ground(&mut app);
        }
        let who = walker(&mut app, DVec3::new(0.0, 0.05, 0.0));
        let end = walk(&mut app, who, Vec3::new(0.0, 0.0, -3.0), 60);
        assert!(
            end.z < -2.5,
            "바닥 {trimesh} 자식 {child}: 1초에 3 m 앞으로: {end:?}"
        );
        assert!(end.y.abs() < 0.05, "바닥 높이 그대로: {end:?}");
    }
}

#[test]
fn character_rides_a_moving_platform() {
    let mut app = app();
    app.world_mut().spawn((
        Name::new("Platform"),
        Transform::from_xyz(0.0, -0.5, 0.0),
        Collider3d::cuboid(4.0, 1.0, 4.0),
        RigidBody3d::kinematic(),
        Velocity3d {
            linear: Vec3::new(1.0, 0.0, 0.0),
            angular: Vec3::ZERO,
        },
    ));
    let who = walker(&mut app, DVec3::new(0.0, 0.05, 0.0));
    let end = walk(&mut app, who, Vec3::ZERO, 60);
    assert!((end.x - 1.0).abs() < 0.15, "발판과 함께 1초에 1 m: {end:?}");
    assert!(end.y.abs() < 0.05, "발판 위에 그대로: {end:?}");
    let walked = walk(&mut app, who, Vec3::new(0.0, 0.0, -1.0), 30);
    assert!(
        (walked.z - end.z + 0.5).abs() < 0.1 && walked.x - end.x > 0.4,
        "발판 위에서도 걷는다 (앞으로 0.5 m, 발판 따라 0.5 m): {end:?} → {walked:?}"
    );
}

#[test]
fn character_climbs_stairs_but_not_walls() {
    let mut app = app();
    ground(&mut app);
    for i in 0..8u8 {
        let height = 0.2 * f32::from(i + 1);
        let top = f64::from(height);
        app.world_mut().spawn((
            Name::new(format!("Step{i}")),
            Transform::from_xyz(0.0, top * 0.5, -0.25 - 0.5 * f64::from(i)),
            Collider3d::cuboid(4.0, height, 0.5),
        ));
    }
    app.world_mut().spawn((
        Name::new("Landing"),
        Transform::from_xyz(0.0, 0.8, -6.0),
        Collider3d::cuboid(4.0, 1.6, 4.0),
    ));
    app.world_mut().spawn((
        Name::new("Wall"),
        Transform::from_xyz(6.0, 1.0, -2.0),
        Collider3d::cuboid(4.0, 2.0, 0.5),
    ));
    let who = walker(&mut app, DVec3::new(0.0, 0.05, 1.0));
    let top = walk(&mut app, who, Vec3::new(0.0, 0.0, -3.0), 120);
    assert!(
        (top.y - 1.6).abs() < 0.1,
        "계단 8칸(1.6 m)을 2초 안에 올라 위 발판에: {top:?}"
    );
    let blocked = walker(&mut app, DVec3::new(6.0, 0.05, 1.0));
    let end = walk(&mut app, blocked, Vec3::new(0.0, 0.0, -3.0), 60);
    assert!(end.z > -1.8 && end.y < 0.1, "2 m 벽은 넘지 못한다: {end:?}");
}

#[test]
fn hinged_door_holds_its_edge_and_swings() {
    let mut app = app();
    let door = app.world_mut().spawn((
        Name::new("Door"),
        Transform::from_xyz(0.0, 1.2, 0.0),
        Collider3d::cuboid(1.4, 2.2, 0.12),
        RigidBody3d::dynamic(),
        Velocity3d {
            linear: Vec3::ZERO,
            angular: Vec3::new(0.0, 1.0, 0.0),
        },
        crate::Joint3d::new(
            "",
            crate::Joint3dKind::Hinge {
                axis: Vec3::Y,
                limits: [0.0, 0.0],
            },
            Vec3::new(-0.7, 0.0, 0.0),
            Vec3::new(-0.7, 1.2, 0.0),
        ),
    ));
    for _ in 0..120 {
        app.update();
    }
    let gap = app
        .world()
        .resource::<PhysicsWorld3d>()
        .map(PhysicsWorld3d::joint_report)
        .and_then(|r| r.first().map(|j| j.2))
        .unwrap_or(9.0);
    let t = app
        .world()
        .get::<Transform>(door)
        .copied()
        .unwrap_or_default();
    assert!(gap < 0.03, "경첩 자리를 지킨다: 간격 {gap}");
    assert!(
        t.rotation.to_axis_angle().1 > 0.3,
        "밀어 준 만큼 돈다: {:?}",
        t.rotation
    );
}
