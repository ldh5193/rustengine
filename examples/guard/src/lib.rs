//! M10 경비병 예제: 비헤이비어 트리 `assets/ai/guard.bt.ron`이 움직이는 경비병.
//!
//! 순찰 지점을 돌다가(순찰) 시야(부채꼴)에 플레이어가 들어오면 쫓고(추격), 놓치면 마지막으로 본 곳에 가서
//! 두리번거린 뒤(조사) 순찰로 돌아간다. 잡히면 플레이어가 시작 위치로 돌아간다.
//!
//! | 키 | 동작 |
//! |---|---|
//! | WASD | 플레이어 이동 |
//! | R | 플레이어를 시작 위치로 |
//! | F4 | 그래프 뷰 (`devtools` 기능) |
//!
//! 경비병 색 = 실행 중인 가지: 초록 순찰, 노랑 조사, 빨강 추격 (UE BT 디버거의 실행 경로 강조를 게임 화면에).
//!
//! 나눈 역할 (UE와 같음):
//! - **감지**(Rust 시스템 `perceive`, UE `AIPerception`): 블랙보드 `target`(엔티티)·`last_seen`(위치)을 쓴다.
//! - **판단**(그래프): 무엇을 할지. 텍스트 파일이라 저장하면 바로 바뀐다.
//! - **행동**(Rust 태스크 `NextWaypoint`·`LookAround`·`Catch` + 기본 `MoveTo`·`Follow`·`Wait`·`ClearKey`).

use std::f64::consts::PI;

use engine::ai::BtRunner;
use engine::prelude::*;

/// 트리 에셋 경로.
pub const TREE: &str = "ai/guard.bt.ron";
/// 플레이어 시작 위치.
pub const PLAYER_START: DVec2 = DVec2::new(-560.0, 300.0);
/// 플레이어 속도 (초당).
pub const PLAYER_SPEED: f64 = 200.0;
/// 경비병 시작 위치 (첫 순찰 지점).
pub const GUARD_START: DVec2 = DVec2::new(-350.0, -180.0);

/// 플레이어.
#[derive(Component, Reflect, Debug, Clone, Default)]
pub struct Player;

/// 경비병의 감지 설정.
#[derive(Component, Reflect, Debug, Clone)]
pub struct Guard {
    /// 시야 거리
    pub sight: f64,
    /// 시야각 (도)
    pub fov_degrees: f64,
    /// 이 거리 안이면 등 뒤라도 알아챈다 (소리)
    pub hearing: f64,
    /// 지난 틱 위치 (바라보는 방향 계산용)
    #[reflect(skip)]
    pub prev: DVec2,
}

impl Default for Guard {
    fn default() -> Self {
        Self {
            sight: 230.0,
            fov_degrees: 100.0,
            hearing: 45.0,
            prev: DVec2::ZERO,
        }
    }
}

/// 순찰 지점 목록.
#[derive(Component, Reflect, Debug, Clone, Default)]
pub struct Patrol {
    /// 지점들 (차례로 돈다)
    pub points: Vec<DVec2>,
    /// 다음 지점 번호
    pub next: u32,
}

/// 잡힌 횟수.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Caught(pub u32);

/// 경비병 예제 기능.
#[derive(Debug, Clone, Copy, Default)]
pub struct GuardPlugin;

impl Plugin for GuardPlugin {
    fn build(&self, app: &mut App) {
        app.register_component::<Player>()
            .register_component::<Guard>()
            .register_component::<Patrol>()
            .register_bt_action::<NextWaypoint>()
            .register_bt_action::<LookAround>()
            .register_bt_action::<Catch>()
            .insert_resource(Caught::default())
            .insert_resource(ClearColor(Color::rgba(0.08, 0.09, 0.11, 1.0)))
            .add_startup_system(level)
            .add_systems(Stage::FixedUpdate, move_player)
            .add_systems(Stage::FixedUpdate, perceive)
            .add_systems(Stage::FixedUpdate, face_movement)
            .add_systems(Stage::Update, show_state)
            .add_systems(Stage::Update, restart);
    }
}

/// 순찰 지점 (사각형 경로).
#[must_use]
pub fn waypoints() -> Vec<DVec2> {
    vec![
        GUARD_START,
        DVec2::new(350.0, -180.0),
        DVec2::new(350.0, 180.0),
        DVec2::new(-350.0, 180.0),
    ]
}

fn level(world: &mut World) {
    world.spawn((
        Name::new("Camera"),
        Camera2d::default(),
        Transform::default(),
    ));
    world.spawn((
        Name::new("Player"),
        Player,
        Transform::from_xyz(PLAYER_START.x, PLAYER_START.y, 1.0),
        Sprite::color(Color::rgba(0.35, 0.65, 1.0, 1.0), Vec2::splat(22.0)),
    ));
    world.spawn((
        Name::new("Guard"),
        Guard {
            prev: GUARD_START,
            ..Guard::default()
        },
        Patrol {
            points: waypoints(),
            next: 1,
        },
        BehaviorTree::new(TREE),
        Transform::from_xyz(GUARD_START.x, GUARD_START.y, 0.5),
        Sprite::color(Color::rgba(0.3, 0.85, 0.4, 1.0), Vec2::splat(26.0)),
    ));
}

fn move_player(keys: Res<Keys>, time: Res<Time>, mut q: Query<&mut Transform, With<Player>>) {
    let mut dir = DVec2::ZERO;
    for (key, d) in [
        (KeyCode::W, DVec2::Y),
        (KeyCode::S, DVec2::NEG_Y),
        (KeyCode::A, DVec2::NEG_X),
        (KeyCode::D, DVec2::X),
    ] {
        if keys.pressed(key) {
            dir += d;
        }
    }
    if dir == DVec2::ZERO {
        return;
    }
    let step = dir.normalize() * PLAYER_SPEED * time.fixed_delta_secs_f64();
    for transform in &mut q {
        transform.translation.x = (transform.translation.x + step.x).clamp(-620.0, 620.0);
        transform.translation.y = (transform.translation.y + step.y).clamp(-340.0, 340.0);
    }
}

/// 경비병이 바라보는 각도 (라디안, +x = 0).
#[must_use]
pub fn facing(transform: &Transform) -> f64 {
    let (axis, angle) = transform.rotation.to_axis_angle();
    let angle = f64::from(angle);
    if axis.z < 0.0 { -angle } else { angle }
}

/// 경비병이 `at`을 볼 수 있는지 (시야 부채꼴 또는 가까운 소리).
#[must_use]
pub fn can_see(guard: &Guard, transform: &Transform, at: DVec2) -> bool {
    let here = transform.translation.truncate();
    let offset = at - here;
    let distance = offset.length();
    if distance <= guard.hearing {
        return true;
    }
    if distance > guard.sight {
        return false;
    }
    let mut diff = offset.y.atan2(offset.x) - facing(transform);
    while diff > PI {
        diff -= 2.0 * PI;
    }
    while diff < -PI {
        diff += 2.0 * PI;
    }
    diff.abs() <= guard.fov_degrees.to_radians() * 0.5
}

/// 감지 (UE `AIPerception`): 보이면 `target`·`last_seen`, 안 보이면 `target`만 지운다.
fn perceive(world: &mut World) {
    let player: Option<(Entity, DVec2)> = world
        .query_filtered::<(Entity, &Transform), With<Player>>()
        .map(|(e, t)| (e, t.translation.truncate()))
        .next();
    let guards: Vec<(Entity, bool)> = world
        .query::<(Entity, &Guard, &Transform)>()
        .map(|(e, g, t)| (e, player.is_some_and(|(_, p)| can_see(g, t, p))))
        .collect();
    for (guard, sees) in guards {
        let Some(blackboard) = world.get_mut::<Blackboard>(guard) else {
            continue;
        };
        match player {
            Some((entity, at)) if sees => {
                blackboard.set("target", BbValue::Entity(entity));
                blackboard.set("last_seen", BbValue::Vec2(at));
            }
            _ => blackboard.clear("target"),
        }
    }
}

/// 움직였으면 움직인 쪽을 바라본다.
fn face_movement(mut q: Query<(&mut Guard, &mut Transform)>) {
    for (guard, transform) in &mut q {
        let here = transform.translation.truncate();
        let moved = here - guard.prev;
        if moved.length_squared() > 1e-6 {
            #[expect(clippy::cast_possible_truncation, reason = "회전은 f32 쿼터니언")]
            let angle = moved.y.atan2(moved.x) as f32;
            transform.rotation = Quat::from_rotation_z(angle);
        }
        guard.prev = here;
    }
}

/// 실행 중인 가지 → 색.
#[must_use]
pub fn state_of(runner: &BtRunner) -> &'static str {
    let path = runner.active_path();
    if path.contains(&"chase") {
        "chase"
    } else if path.contains(&"investigate") {
        "investigate"
    } else {
        "patrol"
    }
}

fn state_color(state: &str) -> Color {
    match state {
        "chase" => Color::rgba(1.0, 0.3, 0.25, 1.0),
        "investigate" => Color::rgba(1.0, 0.85, 0.3, 1.0),
        _ => Color::rgba(0.3, 0.85, 0.4, 1.0),
    }
}

/// 경비병 색과 시야 부채꼴, 순찰 지점, 마지막으로 본 곳을 그린다.
fn show_state(world: &mut World) {
    let found: Vec<(Entity, Guard, Transform)> = world
        .query::<(Entity, &Guard, &Transform)>()
        .map(|(e, g, t)| (e, g.clone(), *t))
        .collect();
    let guards: Vec<(Entity, Guard, Transform, &'static str, Option<DVec2>)> = found
        .into_iter()
        .map(|(e, g, t)| {
            let clue = match world.get::<Blackboard>(e).and_then(|b| b.get("last_seen")) {
                Some(BbValue::Vec2(v)) => Some(*v),
                _ => None,
            };
            let state = world.get::<BtRunner>(e).map_or("patrol", state_of);
            (e, g, t, state, clue)
        })
        .collect();
    let points = waypoints();
    for (entity, guard, transform, state, clue) in guards {
        let color = state_color(state);
        if let Some(sprite) = world.get_mut::<Sprite>(entity) {
            sprite.color = color;
        }
        let Some(draw) = world.resource_mut::<DebugDraw>() else {
            return;
        };
        let here = transform.translation.truncate();
        let face = facing(&transform);
        let half = guard.fov_degrees.to_radians() * 0.5;
        let rim = |a: f64| here + DVec2::new(a.cos(), a.sin()) * guard.sight;
        draw.line(here, rim(face - half), color);
        draw.line(here, rim(face + half), color);
        for i in 0..12 {
            let a = face - half + 2.0 * half * f64::from(i) / 12.0;
            let b = face - half + 2.0 * half * f64::from(i + 1) / 12.0;
            draw.line(rim(a), rim(b), color);
        }
        draw.circle(
            here,
            guard.hearing,
            Color::rgba(color.r, color.g, color.b, 0.35),
        );
        for p in &points {
            draw.circle(*p, 5.0, Color::rgba(0.5, 0.55, 0.6, 1.0));
        }
        if let Some(c) = clue {
            let d = 8.0;
            draw.line(
                c + DVec2::new(-d, -d),
                c + DVec2::new(d, d),
                state_color("investigate"),
            );
            draw.line(
                c + DVec2::new(-d, d),
                c + DVec2::new(d, -d),
                state_color("investigate"),
            );
        }
    }
}

fn restart(keys: Res<Keys>, mut q: Query<&mut Transform, With<Player>>) {
    if keys.just_pressed(KeyCode::R) {
        for transform in &mut q {
            transform.translation = PLAYER_START.extend(1.0);
        }
    }
}

/// 다음 순찰 지점을 블랙보드에 넣고 성공 (지점 목록 = 엔티티의 `Patrol`). 지점이 없으면 실패.
#[derive(Reflect, Debug, Clone, Default)]
pub struct NextWaypoint {
    /// 지점을 넣을 키
    pub out: KeyVec2,
}

impl BtAction for NextWaypoint {
    fn tick(&mut self, ctx: &mut BtContext<'_>) -> Status {
        let Some(patrol) = ctx.world.get_mut::<Patrol>(ctx.entity) else {
            return Status::Failure;
        };
        let count = u32::try_from(patrol.points.len()).unwrap_or(u32::MAX);
        if count == 0 {
            return Status::Failure;
        }
        let point = patrol.points[(patrol.next % count) as usize];
        patrol.next = (patrol.next + 1) % count;
        ctx.blackboard.set(self.out.name(), BbValue::Vec2(point));
        Status::Success
    }
}

/// 제자리에서 좌우로 두리번거린 뒤 성공.
#[derive(Reflect, Debug, Clone)]
pub struct LookAround {
    /// 두리번거리는 시간 (초)
    pub seconds: f64,
    /// 고개 돌리는 폭 (도, 한쪽)
    pub sweep_degrees: f64,
    #[reflect(skip)]
    elapsed: f64,
    #[reflect(skip)]
    start: Option<f64>,
}

impl Default for LookAround {
    fn default() -> Self {
        Self {
            seconds: 2.0,
            sweep_degrees: 70.0,
            elapsed: 0.0,
            start: None,
        }
    }
}

impl BtAction for LookAround {
    fn tick(&mut self, ctx: &mut BtContext<'_>) -> Status {
        self.elapsed += ctx.dt;
        let Some(transform) = ctx.world.get_mut::<Transform>(ctx.entity) else {
            return Status::Failure;
        };
        let start = *self.start.get_or_insert_with(|| facing(transform));
        // 한 번 왼쪽 → 오른쪽 → 가운데로 (사인 곡선)
        let phase = (self.elapsed / self.seconds.max(1e-6)).min(1.0);
        let angle = start + self.sweep_degrees.to_radians() * (phase * 2.0 * PI).sin();
        #[expect(clippy::cast_possible_truncation, reason = "회전은 f32 쿼터니언")]
        let angle = angle as f32;
        transform.rotation = Quat::from_rotation_z(angle);
        if self.elapsed + 1e-9 >= self.seconds {
            Status::Success
        } else {
            Status::Running
        }
    }
}

/// 대상(플레이어)을 잡는다: 시작 위치로 돌려보내고 잡은 횟수를 센다. 대상이 플레이어가 아니면 실패.
#[derive(Reflect, Debug, Clone, Default)]
pub struct Catch {
    /// 잡을 엔티티 키
    pub target: KeyEntity,
}

impl BtAction for Catch {
    fn tick(&mut self, ctx: &mut BtContext<'_>) -> Status {
        let Some(player) = ctx.blackboard.entity(&self.target) else {
            return Status::Failure;
        };
        if !ctx.world.has::<Player>(player) {
            return Status::Failure;
        }
        if let Some(transform) = ctx.world.get_mut::<Transform>(player) {
            transform.translation = PLAYER_START.extend(1.0);
        }
        if let Some(caught) = ctx.world.resource_mut::<Caught>() {
            caught.0 += 1;
            info!(count = caught.0, "경비병이 플레이어를 잡았습니다");
        }
        ctx.blackboard.clear(self.target.name());
        Status::Success
    }
}
