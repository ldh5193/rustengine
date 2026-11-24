//! M7 2D 물리 샌드박스 (계획 A2 완료 기준): 상자 10단 쌓기, 15개 피라미드, 튀는 공, 경사면, 위아래로 움직이는 발판.
//!
//! | 키 | 동작 |
//! |---|---|
//! | Space | 위에서 상자 하나 |
//! | B | 위에서 공 하나 (반발 0.6) |
//! | F3 | 콜라이더·접촉점 표시 (`physics.debug`) |
//! | R | 처음부터 |
//!
//! AI는 같은 것을 MCP로: `physics_contacts`(깨어 있는 수·접촉 수), `physics_raycast`, `physics_debug` + `render_screenshot`.

use engine::physics::{PhysicsMaterial, PhysicsSettings, RigidBody, Velocity};
use engine::prelude::*;

/// 샌드박스 기능. `bench`가 있으면 그 수만큼 강체를 경기장에 쏟아붓는다 (성능 측정).
#[derive(Debug, Clone, Copy, Default)]
pub struct SandboxPlugin {
    /// 성능 측정용 강체 수
    pub bench: Option<u32>,
}

/// 샌드박스가 만든 엔티티 표시 (R로 지울 대상).
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct SandboxItem;

/// 움직이는 발판: 위아래로 왕복한다 (키네마틱).
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct Elevator {
    /// 아래 끝 y
    pub low: f64,
    /// 위 끝 y
    pub high: f64,
}

/// 바닥 윗면 y.
pub const FLOOR_Y: f64 = -300.0;
/// 상자 한 변.
pub const BOX: f32 = 20.0;

fn gray() -> Color {
    Color::rgba(0.25, 0.27, 0.33, 1.0)
}

fn static_box(world: &mut World, name: &str, at: DVec2, size: Vec2, angle: f32) {
    world.spawn((
        Name::new(name),
        SandboxItem,
        Transform::from_xyz(at.x, at.y, 0.0).with_rotation(Quat::from_rotation_z(angle)),
        Collider::rect(f64::from(size.x), f64::from(size.y)),
        Sprite::color(gray(), size),
    ));
}

/// 움직이는 상자 하나.
pub fn spawn_box(world: &mut World, name: &str, x: f64, y: f64, color: Color) -> Entity {
    world.spawn((
        Name::new(name),
        SandboxItem,
        Transform::from_xyz(x, y, 0.0),
        Collider::rect(f64::from(BOX), f64::from(BOX)),
        RigidBody::dynamic(),
        Sprite::color(color, Vec2::splat(BOX)),
    ))
}

/// 튀는 공 하나.
pub fn spawn_ball(world: &mut World, name: &str, x: f64, y: f64) -> Entity {
    world.spawn((
        Name::new(name),
        SandboxItem,
        Transform::from_xyz(x, y, 0.0),
        Collider::circle(8.0),
        RigidBody::dynamic(),
        PhysicsMaterial {
            restitution: 0.6,
            ..PhysicsMaterial::default()
        },
        Sprite {
            size: Vec2::splat(16.0),
            ..Sprite::image("images/coin.png")
        },
    ))
}

fn level(world: &mut World) {
    let box_size = f64::from(BOX);
    world.spawn((
        Name::new("Camera"),
        SandboxItem,
        Camera2d::default(),
        Transform::default(),
    ));
    static_box(
        world,
        "Floor",
        DVec2::new(0.0, FLOOR_Y - 20.0),
        Vec2::new(1240.0, 40.0),
        0.0,
    );
    static_box(
        world,
        "WallLeft",
        DVec2::new(-610.0, 0.0),
        Vec2::new(20.0, 700.0),
        0.0,
    );
    static_box(
        world,
        "WallRight",
        DVec2::new(610.0, 0.0),
        Vec2::new(20.0, 700.0),
        0.0,
    );
    // 10단 쌓기
    for i in 0..10u8 {
        let shade = 0.45 + f32::from(i) * 0.05;
        spawn_box(
            world,
            &format!("Stack{i}"),
            -350.0,
            FLOOR_Y + box_size * (0.5 + f64::from(i)),
            Color::rgba(shade, 0.55, 0.9, 1.0),
        );
    }
    // 피라미드 5-4-3-2-1
    for row in 0..5u8 {
        for col in 0..(5 - row) {
            let x = -100.0 + (f64::from(col) - f64::from(4 - row) * 0.5) * (box_size + 1.0);
            spawn_box(
                world,
                &format!("Pyramid{row}_{col}"),
                x,
                FLOOR_Y + box_size * (0.5 + f64::from(row)),
                Color::rgba(0.95, 0.65 - f32::from(row) * 0.08, 0.3, 1.0),
            );
        }
    }
    // 움직이는 발판 + 그 위의 상자
    world.spawn((
        Name::new("Elevator"),
        SandboxItem,
        Elevator {
            low: FLOOR_Y + 20.0,
            high: FLOOR_Y + 220.0,
        },
        Transform::from_xyz(150.0, FLOOR_Y + 20.0, 0.0),
        Collider::rect(120.0, 12.0),
        RigidBody::kinematic(),
        Velocity {
            linear: DVec2::new(0.0, 60.0),
            angular: 0.0,
        },
        Sprite::color(Color::rgba(0.4, 0.9, 0.5, 1.0), Vec2::new(120.0, 12.0)),
    ));
    spawn_box(
        world,
        "Rider",
        150.0,
        FLOOR_Y + 36.0,
        Color::rgba(0.9, 0.9, 0.95, 1.0),
    );
    // 경사면 (돌린 정적 상자) 위로 굴러 내려갈 공
    static_box(
        world,
        "Ramp",
        DVec2::new(430.0, FLOOR_Y + 90.0),
        Vec2::new(260.0, 12.0),
        0.35,
    );
    spawn_ball(world, "Ball", 520.0, FLOOR_Y + 260.0);
}

/// 성능 측정: 경기장 안에 `n`개를 격자로 띄워 떨어뜨린다 (상자·공 반반).
fn bench(world: &mut World, n: u32) {
    level(world);
    let columns = 40;
    for i in 0..n {
        let x = -500.0 + f64::from(i % columns) * 25.0;
        let y = -100.0 + f64::from(i / columns) * 25.0;
        if i % 2 == 0 {
            spawn_box(world, "Bench", x, y, Color::rgba(0.6, 0.6, 0.6, 1.0));
        } else {
            spawn_ball(world, "Bench", x, y);
        }
    }
}

/// 발판을 위아래 끝에서 되돌린다.
fn elevators(mut q: Query<(&Elevator, &Transform, &mut Velocity)>) {
    for (elevator, transform, velocity) in &mut q {
        let y = transform.translation.y;
        let going_up = velocity.linear.y > 0.0;
        if (going_up && y >= elevator.high) || (!going_up && y <= elevator.low) {
            velocity.linear.y = -velocity.linear.y;
        }
    }
}

/// Space·B·F3·R.
fn controls(world: &mut World) {
    let Some(actions) = world.resource::<Actions>() else {
        return;
    };
    let (drop_box, drop_ball, debug, reset) = (
        actions.just_pressed("drop_box"),
        actions.just_pressed("drop_ball"),
        actions.just_pressed("debug"),
        actions.just_pressed("reset"),
    );
    if !(drop_box || drop_ball || debug || reset) {
        return;
    }
    let x = world
        .resource_mut::<Rng>()
        .map_or(0, |r| r.next_u64() % 800);
    let x = f64::from(u32::try_from(x).unwrap_or(0)) - 400.0;
    if drop_box {
        spawn_box(world, "Dropped", x, 300.0, Color::rgba(0.9, 0.4, 0.5, 1.0));
    }
    if drop_ball {
        spawn_ball(world, "Dropped", x, 300.0);
    }
    if debug && let Some(settings) = world.resource_mut::<PhysicsSettings>() {
        settings.debug_colliders = !settings.debug_colliders;
    }
    if reset {
        let items: Vec<Entity> = world
            .query_filtered::<Entity, With<SandboxItem>>()
            .collect();
        for entity in items {
            world.despawn(entity);
        }
        level(world);
        info!("처음부터");
    }
}

impl Plugin for SandboxPlugin {
    fn build(&self, app: &mut App) {
        let n = self.bench;
        app.insert_resource(
            ActionMap::default()
                .bind("drop_box", KeyCode::Space)
                .bind("drop_ball", KeyCode::B)
                .bind("debug", KeyCode::F3)
                .bind("reset", KeyCode::R),
        )
        .add_startup_system(move |world: &mut World| match n {
            Some(n) => bench(world, n),
            None => level(world),
        })
        .add_systems(Stage::Update, elevators)
        .add_systems(Stage::Update, controls);
    }
}
