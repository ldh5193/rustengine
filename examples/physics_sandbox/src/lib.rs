//! M7 2D 물리 샌드박스: 상자 쌓기, 피라미드, 공, 경사면, 움직이는 발판, 캐릭터(M27).

use engine::physics::{
    CharacterController2d, PhysicsMaterial, PhysicsSettings, RigidBody, Velocity,
};
use engine::prelude::*;

/// 샌드박스 기능. `bench`가 있으면 그 수만큼 강체를 쏟아붓는다.
#[derive(Debug, Clone, Copy, Default)]
pub struct SandboxPlugin {
    /// 성능 측정용 강체 수
    pub bench: Option<u32>,
}

/// 샌드박스가 만든 엔티티 표시 (R로 지울 대상).
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct SandboxItem;

/// 위아래로 왕복하는 키네마틱 발판.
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
    static_box(
        world,
        "Ramp",
        DVec2::new(430.0, FLOOR_Y + 90.0),
        Vec2::new(260.0, 12.0),
        0.35,
    );
    spawn_ball(world, "Ball", 520.0, FLOOR_Y + 260.0);
    platformer(world);
    joints(world);
}

/// 왼쪽 위 흔들다리(널빤지 6장 핀 관절)와 진자(막대 관절).
fn joints(world: &mut World) {
    let y = FLOOR_Y + 300.0;
    let post = |world: &mut World, name: &str, x: f64| {
        world.spawn((
            Name::new(name),
            SandboxItem,
            Transform::from_xyz(x, y, 0.0),
            Collider::rect(6.0, 6.0),
            Sprite::color(gray(), Vec2::new(6.0, 6.0)),
        ))
    };
    let left = post(world, "PostLeft", -560.0);
    post(world, "PostRight", -380.0);
    world.insert(
        left,
        Joint2d::new(
            "Plank0",
            JointKind::Revolute,
            DVec2::ZERO,
            DVec2::new(-15.0, 0.0),
        ),
    );
    for i in 0..6u8 {
        let next = if i == 5 {
            "PostRight".to_owned()
        } else {
            format!("Plank{}", i + 1)
        };
        let (anchor_b, x) = (
            if i == 5 {
                DVec2::ZERO
            } else {
                DVec2::new(-15.0, 0.0)
            },
            -545.0 + 30.0 * f64::from(i),
        );
        world.spawn((
            Name::new(format!("Plank{i}")),
            SandboxItem,
            Transform::from_xyz(x, y, 0.0),
            Collider::rect(28.0, 4.0),
            RigidBody::dynamic(),
            Joint2d::new(&next, JointKind::Revolute, DVec2::new(15.0, 0.0), anchor_b),
            Sprite::color(Color::rgba(0.7, 0.5, 0.3, 1.0), Vec2::new(28.0, 4.0)),
        ));
    }
    world.spawn((
        Name::new("Pendulum"),
        SandboxItem,
        Transform::from_xyz(-140.0, FLOOR_Y + 420.0, 0.0),
        Collider::circle(8.0),
        RigidBody::dynamic(),
        Joint2d::new(
            "",
            JointKind::Distance { length: 0.0 },
            DVec2::ZERO,
            DVec2::new(-200.0, FLOOR_Y + 420.0),
        ),
        Sprite::color(Color::rgba(0.9, 0.3, 0.3, 1.0), Vec2::new(16.0, 16.0)),
    ));
}

/// 캐릭터 놀이터: 계단, 한쪽 발판, Hero.
fn platformer(world: &mut World) {
    for i in 0..3u8 {
        let height = 6.0 * f32::from(i + 1);
        let right = -488.0 - 24.0 * f32::from(i);
        let left = if i == 2 { -600.0 } else { right - 24.0 };
        static_box(
            world,
            &format!("Step{i}"),
            DVec2::new(
                f64::from(left + right) * 0.5,
                FLOOR_Y + f64::from(height) * 0.5,
            ),
            Vec2::new(right - left, height),
            0.0,
        );
    }
    world.spawn((
        Name::new("Ledge"),
        SandboxItem,
        Transform::from_xyz(250.0, FLOOR_Y + 80.0, 0.0),
        Collider::rect(100.0, 8.0).one_way(),
        Sprite::color(Color::rgba(0.75, 0.6, 0.35, 1.0), Vec2::new(100.0, 8.0)),
    ));
    world.spawn((
        Name::new("Hero"),
        SandboxItem,
        Transform::from_xyz(250.0, FLOOR_Y + 12.0, 0.0),
        Collider::capsule(10.0, 24.0),
        CharacterController2d {
            step_height: 8.0,
            follow_slopes: true,
            ..CharacterController2d::default()
        },
        Interpolate::default(),
        Sprite::color(Color::rgba(1.0, 0.85, 0.3, 1.0), Vec2::new(10.0, 24.0)),
    ));
}

/// 캐릭터 이동 속도 (초당).
pub const HERO_SPEED: f64 = 160.0;
/// 점프 속도 (초당).
pub const HERO_JUMP: f64 = 420.0;

fn hero(actions: Res<Actions>, mut q: Query<&mut CharacterController2d>) {
    for c in &mut q {
        c.velocity.x = f64::from(actions.axis("left", "right")) * HERO_SPEED;
        if actions.just_pressed("jump") {
            if actions.pressed("down") && c.grounded() {
                c.drop_through(0.25);
            } else {
                c.request_jump(HERO_JUMP);
            }
        }
        if actions.just_released("jump") {
            c.cut_jump(0.5);
        }
    }
}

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

fn elevators(mut q: Query<(&Elevator, &Transform, &mut Velocity)>) {
    for (elevator, transform, velocity) in &mut q {
        let y = transform.translation.y;
        let going_up = velocity.linear.y > 0.0;
        if (going_up && y >= elevator.high) || (!going_up && y <= elevator.low) {
            velocity.linear.y = -velocity.linear.y;
        }
    }
}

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
                .bind("reset", KeyCode::R)
                .bind("left", KeyCode::A)
                .bind("left", KeyCode::ArrowLeft)
                .bind("left", GamepadAxis::LeftStickX.negative())
                .bind("right", KeyCode::D)
                .bind("right", KeyCode::ArrowRight)
                .bind("right", GamepadAxis::LeftStickX.positive())
                .bind("jump", KeyCode::W)
                .bind("jump", KeyCode::ArrowUp)
                .bind("jump", GamepadButton::South)
                .bind("down", KeyCode::S)
                .bind("down", KeyCode::ArrowDown)
                .bind("down", GamepadButton::DPadDown),
        )
        .add_startup_system(move |world: &mut World| match n {
            Some(n) => bench(world, n),
            None => level(world),
        })
        .add_systems(Stage::Update, elevators)
        .add_systems(Stage::Update, hero)
        .add_systems(Stage::Update, controls);
    }
}
