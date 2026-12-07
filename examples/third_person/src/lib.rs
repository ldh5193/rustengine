//! M46 3D 캐릭터 예제: 삼각형 메시 지형(계단·경사·벽) 위를 3인칭 카메라와 걷고, 움직이는 발판·문 경첩·밧줄 진자·목표 구역(센서).

use engine::prelude::*;
use engine::scene::load_scene_file;

/// 주인공 이동 값.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct Player {
    /// 걷기 속도 (m/s)
    pub walk: f32,
    /// 달리기 속도 (m/s)
    pub run: f32,
    /// 점프 속도 (m/s)
    pub jump: f32,
}

impl Default for Player {
    fn default() -> Self {
        Self {
            walk: 3.0,
            run: 6.5,
            jump: 6.5,
        }
    }
}

/// 왕복하는 키네마틱 발판: `travel`만큼 가고 돌아온다 (`period`초 한 바퀴).
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct Mover {
    /// 한쪽 끝까지 이동 (m)
    pub travel: Vec3,
    /// 왕복 시간 (초)
    pub period: f32,
    /// 지난 시간 (저장하지 않음)
    #[reflect(skip)]
    pub time: f32,
}

/// 들어가면 세는 목표 구역 (센서 콜라이더와 함께).
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct GoalZone {
    /// 들어간 횟수
    pub reached: u32,
}

/// 시작 씬: `--scene <에셋 경로>`(예: `scenes/terrain.scene.ron`), 없으면 시험장.
fn load(world: &mut World) {
    let scene = world
        .resource::<AppArgs>()
        .and_then(|a| {
            let at = a.rest.iter().position(|r| r == "--scene")?;
            a.rest.get(at + 1).cloned()
        })
        .unwrap_or_else(|| "scenes/third_person.scene.ron".to_owned());
    let path = world.resource::<AssetServer>().map_or_else(
        || std::path::PathBuf::from("assets").join(&scene),
        |assets| assets.path(&scene),
    );
    if let Err(error) = load_scene_file(world, &path) {
        error!(%error, "씬 로드 실패");
        request_exit(world, AppExit::Error(3));
    }
}

/// 입력 → 카메라 기준 이동·회전·점프, 모델 애니메이션 속도.
fn control(world: &mut World) {
    let Some(actions) = world.resource::<Actions>().cloned() else {
        return;
    };
    let basis = world
        .query::<&CameraFollow3d>()
        .next()
        .map_or((Vec3::NEG_Z, Vec3::X), CameraFollow3d::move_basis);
    let input = actions.vector("left", "right", "down", "up");
    let wish = basis.0 * input.y + basis.1 * input.x;
    let players: Vec<(Entity, Player)> = world
        .query::<(Entity, &Player)>()
        .map(|(e, p)| (e, p.clone()))
        .collect();
    for (entity, player) in players {
        let speed = if actions.pressed("run") {
            player.run
        } else {
            player.walk
        };
        let Some(c) = world.get_mut::<CharacterController3d>(entity) else {
            continue;
        };
        c.velocity.x = wish.x * speed;
        c.velocity.z = wish.z * speed;
        if actions.just_pressed("jump") {
            c.request_jump(player.jump);
        }
        if actions.just_released("jump") {
            c.cut_jump(0.5);
        }
        let flat = Vec3::new(c.velocity.x, 0.0, c.velocity.z);
        if flat.length() > 0.1
            && let Some(t) = world.get_mut::<Transform>(entity)
        {
            let face = Quat::from_rotation_y(f32::atan2(flat.x, flat.z));
            t.rotation = t.rotation.slerp(face, 0.25);
        }
        let model = world
            .children(entity)
            .iter()
            .copied()
            .find(|e| world.get::<Animator3d>(*e).is_some());
        if let Some(animator) = model.and_then(|m| world.get_mut::<Animator3d>(m)) {
            animator.set("speed", flat.length());
        }
    }
}

/// 발판 왕복: 속도를 정하면 물리가 옮긴다.
fn movers(time: Res<Time>, mut q: Query<(&mut Mover, &mut Velocity3d)>) {
    for (mover, velocity) in &mut q {
        if mover.period <= 0.0 {
            continue;
        }
        mover.time = (mover.time + time.fixed_delta_secs()).rem_euclid(mover.period);
        let out = mover.time < mover.period * 0.5;
        let speed = mover.travel / (mover.period * 0.5);
        velocity.linear = if out { speed } else { -speed };
    }
}

/// 목표 구역에 주인공이 들어가면 센다.
fn goals(world: &mut World) {
    let started: Vec<(Entity, Entity)> = world
        .resource::<CollisionEvents3d>()
        .map_or_else(Vec::new, |e| e.started.iter().map(|c| (c.a, c.b)).collect());
    let players: Vec<Entity> = world.query_filtered::<Entity, With<Player>>().collect();
    for (a, b) in started {
        for player in &players {
            let other = if a == *player {
                b
            } else if b == *player {
                a
            } else {
                continue;
            };
            if let Some(goal) = world.get_mut::<GoalZone>(other) {
                goal.reached += 1;
                info!(reached = goal.reached, "목표 구역 도착");
            }
        }
    }
}

/// 3인칭 예제 플러그인.
#[derive(Debug, Clone, Copy, Default)]
pub struct ThirdPersonPlugin;

impl Plugin for ThirdPersonPlugin {
    fn build(&self, app: &mut App) {
        app.register_component::<Player>()
            .register_component::<Mover>()
            .register_component::<GoalZone>()
            .insert_resource(
                ActionMap::default()
                    .bind("up", KeyCode::W)
                    .bind("down", KeyCode::S)
                    .bind("left", KeyCode::A)
                    .bind("right", KeyCode::D)
                    .bind("up", KeyCode::ArrowUp)
                    .bind("down", KeyCode::ArrowDown)
                    .bind("left", KeyCode::ArrowLeft)
                    .bind("right", KeyCode::ArrowRight)
                    .bind("jump", KeyCode::Space)
                    .bind("run", KeyCode::ShiftLeft)
                    .bind("up", GamepadAxis::LeftStickY.positive())
                    .bind("down", GamepadAxis::LeftStickY.negative())
                    .bind("left", GamepadAxis::LeftStickX.negative())
                    .bind("right", GamepadAxis::LeftStickX.positive())
                    .bind("jump", GamepadButton::South)
                    .bind("run", GamepadButton::West)
                    .deadzone(0.2),
            )
            .add_startup_system(load)
            .add_systems(Stage::Update, control)
            .add_systems(Stage::FixedUpdate, movers)
            .add_systems(Stage::PostUpdate, goals);
    }
}
