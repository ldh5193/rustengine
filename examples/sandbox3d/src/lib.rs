//! M11 3D 물리 + 오디오 샌드박스: 상자 10단 탑, 경사면을 굴러가는 공, 웅웅거리는 발전기, 던지는 공.
//!
//! | 조작 | |
//! |---|---|
//! | 왼쪽 버튼 끌기 / 휠 | 궤도 카메라 회전 / 거리 |
//! | Space | 카메라가 보는 쪽으로 공 던지기 (휙 소리) |
//! | F3 | 콜라이더·접촉점 표시 (`physics3d.debug`) |
//! | R | 처음부터 |
//!
//! 부딪히면 그 자리에서 충돌음이 난다 (부딪힌 속도 → 크기). 귀는 카메라(`AudioListener`)라
//! 왼쪽에서 무너지면 왼쪽 스피커가 크다. 발전기(`Generator`)는 반복음을 내며, 밀려나면 소리도 따라간다.
//!
//! AI는 같은 것을 MCP로: `physics3d_contacts`, `physics3d_raycast`, `physics3d_debug` + `render_screenshot`, `audio_status`, `audio_capture`.

use engine::physics3d::PhysicsSettings3d;
use engine::prelude::*;

/// 충돌음 파일.
pub const IMPACT: &str = "audio/impact.wav";
/// 던지는 소리.
pub const THROW: &str = "audio/throw.wav";
/// 발전기 반복음.
pub const HUM: &str = "audio/hum.wav";
/// 탑 위치 (x, z).
pub const TOWER: DVec3 = DVec3::new(0.0, 0.0, -2.0);
/// 탑 층수.
pub const FLOORS: u32 = 10;
/// 이보다 느리게 부딪히면 소리를 내지 않는다 (m/s).
pub const QUIET_BELOW: f32 = 0.8;

/// 샌드박스가 만든 엔티티 (R로 지울 대상).
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct SandboxItem;

/// 던진 공.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
pub struct Thrown;

/// 궤도 카메라 (`viewer3d`와 같음).
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Orbit {
    /// 바라보는 점
    pub target: DVec3,
    /// 좌우 각 (라디안)
    pub yaw: f32,
    /// 위아래 각 (라디안, 위가 +)
    pub pitch: f32,
    /// 거리 (m)
    pub distance: f32,
}

impl Default for Orbit {
    fn default() -> Self {
        Self {
            target: DVec3::new(0.0, 2.5, -1.0),
            yaw: 0.35,
            pitch: 0.32,
            distance: 17.0,
        }
    }
}

impl Orbit {
    /// 이 궤도의 카메라 위치·방향.
    #[must_use]
    pub fn transform(&self) -> Transform {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        let offset = DVec3::new(f64::from(sy * cp), f64::from(sp), f64::from(cy * cp))
            * f64::from(self.distance);
        Transform::from_translation(self.target + offset).looking_at(self.target, Vec3::Y)
    }
}

fn orbit(
    buttons: Res<MouseButtons>,
    mouse: Res<Mouse>,
    mut cameras: Query<(&mut Orbit, &mut Transform)>,
) {
    for (orbit, transform) in &mut cameras {
        if buttons.pressed(MouseButton::Left) {
            orbit.yaw -= mouse.delta.x * 0.008;
            orbit.pitch = (orbit.pitch + mouse.delta.y * 0.008).clamp(-0.2, 1.45);
        }
        orbit.distance = (orbit.distance * (1.0 - mouse.wheel * 0.1)).clamp(3.0, 60.0);
        *transform = orbit.transform();
    }
}

fn solid(world: &mut World, name: &str, at: Transform, size: Vec3, color: Color) -> Entity {
    world.spawn((
        Name::new(name),
        SandboxItem,
        at.with_scale(size),
        Mesh3d::cube(1.0),
        Material3d {
            roughness: 0.8,
            ..Material3d::color(color)
        },
        Collider3d::cuboid(1.0, 1.0, 1.0),
    ))
}

/// 움직이는 상자 하나 (한 변 1 m).
pub fn spawn_crate(world: &mut World, name: &str, at: DVec3, color: Color) -> Entity {
    world.spawn((
        Name::new(name),
        SandboxItem,
        Transform::from_translation(at),
        Mesh3d::cube(1.0),
        Material3d::color(color),
        Collider3d::cuboid(1.0, 1.0, 1.0),
        RigidBody3d::dynamic(),
        PhysicsMaterial3d {
            friction: 0.7,
            ..PhysicsMaterial3d::default()
        },
    ))
}

/// 공 하나.
pub fn spawn_ball(world: &mut World, name: &str, at: DVec3, velocity: Vec3) -> Entity {
    world.spawn((
        Name::new(name),
        SandboxItem,
        Thrown,
        Transform::from_translation(at),
        Mesh3d::sphere(0.35),
        Material3d {
            metallic: 0.9,
            roughness: 0.25,
            ..Material3d::color(Color::rgba(0.85, 0.85, 0.9, 1.0))
        },
        Collider3d::ball(0.35),
        RigidBody3d::dynamic().with_ccd(),
        PhysicsMaterial3d {
            density: 8.0,
            friction: 0.4,
            restitution: 0.3,
        },
        Velocity3d {
            linear: velocity,
            angular: Vec3::ZERO,
        },
    ))
}

/// 장면 전체 (R로 다시 만든다).
pub fn build_level(world: &mut World) {
    // 바닥 (윗면 y = 0)
    world.spawn((
        Name::new("Floor"),
        SandboxItem,
        Transform::default(),
        Mesh3d::plane(40.0),
        Material3d {
            roughness: 0.95,
            ..Material3d::color(Color::rgba(0.42, 0.44, 0.46, 1.0))
        },
        Collider3d {
            offset: Vec3::new(0.0, -0.25, 0.0),
            ..Collider3d::cuboid(40.0, 0.5, 40.0)
        },
    ));
    // 상자 10단 탑 (0.01 m씩 띄워 놓는다)
    for i in 0..FLOORS {
        let shade = f32::from(u8::try_from(i).unwrap_or(0)) / 10.0;
        spawn_crate(
            world,
            &format!("Box{i}"),
            TOWER + DVec3::new(0.0, 0.5 + f64::from(i) * 1.01, 0.0),
            Color::rgba(0.85, 0.35 + shade * 0.4, 0.15, 1.0),
        );
    }
    // 경사면과 그 위의 공
    solid(
        world,
        "Ramp",
        Transform::from_xyz(6.0, 1.2, 2.0).with_rotation(Quat::from_rotation_z(0.42)),
        Vec3::new(6.0, 0.3, 2.5),
        Color::rgba(0.25, 0.4, 0.75, 1.0),
    );
    spawn_ball(world, "Roller", DVec3::new(8.2, 3.2, 2.0), Vec3::ZERO);
    // 발전기: 반복음, 밀려나면 소리도 따라간다
    world.spawn((
        Name::new("Generator"),
        SandboxItem,
        Transform::from_xyz(-6.0, 0.6, 1.5),
        Mesh3d::cube(1.2),
        Material3d {
            emissive: Color::rgba(0.2, 0.9, 0.4, 1.0),
            emissive_strength: 2.0,
            ..Material3d::color(Color::rgba(0.1, 0.3, 0.15, 1.0))
        },
        Collider3d::cuboid(1.2, 1.2, 1.2),
        RigidBody3d::dynamic(),
        AudioSource::looping(HUM).volume(-6.0).distances(1.5, 25.0),
    ));
}

fn setup(world: &mut World) {
    let orbit = Orbit::default();
    world.spawn((
        Name::new("Camera"),
        Camera3d {
            exposure_ev100: 12.0,
            ..Camera3d::default()
        },
        AudioListener,
        orbit,
        orbit.transform(),
    ));
    world.spawn((
        Name::new("Sun"),
        DirectionalLight::default(),
        Transform::from_xyz(-6.0, 10.0, 4.0).looking_at(DVec3::ZERO, Vec3::Y),
    ));
    world.spawn((
        Name::new("Sky"),
        AmbientLight {
            color: Color::rgba(0.55, 0.7, 1.0, 1.0),
            brightness: 450.0,
        },
    ));
    build_level(world);
}

/// Space = 던지기, R = 처음부터, F3 = 콜라이더.
fn controls(world: &mut World) {
    let Some(keys) = world.resource::<Keys>() else {
        return;
    };
    let (throw, reset, debug) = (
        keys.just_pressed(KeyCode::Space),
        keys.just_pressed(KeyCode::R),
        keys.just_pressed(KeyCode::F3),
    );
    if debug && let Some(settings) = world.resource_mut::<PhysicsSettings3d>() {
        settings.debug_colliders = !settings.debug_colliders;
    }
    if reset {
        let items: Vec<Entity> = world
            .query::<(Entity, &SandboxItem)>()
            .map(|(e, _)| e)
            .collect();
        for entity in items {
            world.despawn(entity);
        }
        build_level(world);
    }
    if throw {
        let eye = world
            .query::<(&Camera3d, &Transform)>()
            .next()
            .map(|(_, t)| *t);
        if let Some(eye) = eye {
            let forward = eye.rotation * Vec3::NEG_Z;
            let aim = (forward + Vec3::Y * 0.12).normalize();
            throw_ball(world, eye.translation + aim.as_dvec3() * 1.5, aim * 22.0);
        }
    }
}

/// 공을 던진다 (휙 소리와 함께). 이름은 `Shot0`, `Shot1` ..
pub fn throw_ball(world: &mut World, from: DVec3, velocity: Vec3) -> Entity {
    let count = world.query::<&Thrown>().count();
    let ball = spawn_ball(world, &format!("Shot{count}"), from, velocity);
    if let Some(audio) = world.resource_mut::<Audio>() {
        audio.play_at(THROW, from, -4.0);
    }
    ball
}

/// 부딪힌 속도 → 충돌음 크기 (dB): 0.8 m/s = -18 dB, 8 m/s 이상 = 0 dB.
#[must_use]
pub fn impact_volume(speed: f32) -> f32 {
    let t = ((speed - QUIET_BELOW) / (8.0 - QUIET_BELOW)).clamp(0.0, 1.0);
    -18.0 + 18.0 * t.sqrt()
}

/// 이번 프레임에 부딪힌 곳마다 충돌음 (한 프레임 최대 6개, 빠른 순).
fn impact_sounds(events: Res<CollisionEvents3d>, mut audio: ResMut<Audio>) {
    let mut hits: Vec<&Collision3d> = events
        .started
        .iter()
        .filter(|c| !c.sensor && c.impact_speed >= QUIET_BELOW)
        .collect();
    hits.sort_by(|a, b| b.impact_speed.total_cmp(&a.impact_speed));
    for hit in hits.into_iter().take(6) {
        let pitch = 0.85 + f32::from(u8::try_from(hit.b.index() % 7).unwrap_or(0)) * 0.05;
        audio.play_with(PlayRequest {
            position: Some(hit.point),
            volume_db: impact_volume(hit.impact_speed),
            pitch,
            min_distance: 3.0,
            max_distance: 50.0,
            ..PlayRequest::new(IMPACT)
        });
    }
}

/// 샌드박스 기능.
#[derive(Debug, Clone, Copy, Default)]
pub struct Sandbox3dPlugin;

impl Plugin for Sandbox3dPlugin {
    fn build(&self, app: &mut App) {
        app.register_component::<Orbit>()
            .register_component::<Thrown>()
            .insert_resource(ClearColor(Color::srgb(0.07, 0.08, 0.11)))
            .add_startup_system(setup)
            .add_systems(Stage::Update, orbit)
            .add_systems(Stage::Update, controls)
            .add_systems(Stage::Update, impact_sounds);
    }
}
