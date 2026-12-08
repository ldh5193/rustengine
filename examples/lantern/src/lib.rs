//! M44 2D 검증 게임 "lantern": 등불을 든 주인공이 밤의 들판을 지나 깃발까지 간다.

use engine::command::{Access, Command, CommandContext, CommandError, Json, json};
use engine::flow::save_slot;
use engine::prelude::*;

/// 주인공 상태 (HUD 바인딩 `Player:LanternPlayer.*`).
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct LanternPlayer {
    /// 남은 목숨
    pub hearts: u32,
    /// 모은 동전
    pub coins: u32,
    /// 이번 판 시간 (초)
    pub time: f32,
    /// 남은 무적 시간
    pub invulnerable: f32,
    /// 다시 시작할 자리
    pub checkpoint: DVec2,
}

impl Default for LanternPlayer {
    fn default() -> Self {
        Self {
            hearts: 3,
            coins: 0,
            time: 0.0,
            invulnerable: 0.0,
            checkpoint: DVec2::ZERO,
        }
    }
}

/// 저장하는 진행·설정 (`Persistent` 엔티티 "Progress").
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct LanternProgress {
    /// 최고 동전 수
    pub best_coins: u32,
    /// 최고 시간 (초, 0 = 기록 없음)
    pub best_time: f32,
    /// 마스터 음량 (dB)
    pub volume_db: f32,
    /// 언어 (문자열 표 이름)
    pub language: String,
}

impl Default for LanternProgress {
    fn default() -> Self {
        Self {
            best_coins: 0,
            best_time: 0.0,
            volume_db: 0.0,
            language: "한국어".to_owned(),
        }
    }
}

/// 좌우로 오가는 적. 벽이나 낭떠러지에서 돈다.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct Patrol {
    /// 속도 (초당)
    pub speed: f64,
    /// 방향 (1 오른쪽, -1 왼쪽)
    pub dir: f64,
}

impl Default for Patrol {
    fn default() -> Self {
        Self {
            speed: 40.0,
            dir: -1.0,
        }
    }
}

/// 먹으면 동전 하나.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct Pickup;

/// 닿으면 목숨 하나를 잃는 것 (가시).
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct Hazard;

/// 닿으면 도착.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct Goal;

/// 타이틀 씬.
pub const TITLE_SCENE: &str = "scenes/lantern_title.scene.ron";
/// 1단계 씬.
pub const LEVEL_SCENE: &str = "scenes/lantern_1.scene.ron";
/// 도착하면 덧붙이는 결과 창.
pub const CLEAR_SCENE: &str = "scenes/lantern_clear.scene.ron";
/// 저장 슬롯.
pub const SLOT: &str = "lantern";
/// 걷기 속도 (초당).
pub const RUN_SPEED: f64 = 110.0;
/// 점프 속도 (초당).
pub const JUMP_SPEED: f64 = 330.0;
/// 이 높이 아래로 떨어지면 목숨 하나를 잃고 체크포인트로.
pub const FALL_Y: f64 = -60.0;

/// 일시정지를 켜고 끈다 (메뉴 버튼·게임 패드 Start·Esc와 같은 경로).
#[derive(Reflect, Default)]
struct PauseCommand {
    /// 멈춤 여부 (빼면 뒤집기)
    paused: Option<bool>,
}

impl Command for PauseCommand {
    const NAME: &'static str = "lantern.pause";
    const ACCESS: Access = Access::Write;
    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let paused = set_pause(ctx.world, self.paused);
        Ok(json!({ "paused": paused }))
    }
}

fn set_pause(world: &mut World, paused: Option<bool>) -> bool {
    let now = world.resource::<Time>().is_some_and(|t| t.scale() == 0.0);
    let next = paused.unwrap_or(!now);
    if let Some(time) = world.resource_mut::<Time>() {
        time.set_scale(if next { 0.0 } else { 1.0 });
    }
    let menu = world
        .query::<(Entity, &Name)>()
        .find(|(_, n)| n.as_str() == "PauseMenu")
        .map(|(e, _)| e);
    if let Some(node) = menu.and_then(|e| world.get_mut::<UiNode>(e)) {
        node.visible = next;
    }
    next
}

/// `--title`이면 타이틀부터, 아니면 바로 1단계.
fn start(world: &mut World) {
    let title = world
        .resource::<AppArgs>()
        .is_some_and(|a| a.rest.iter().any(|r| r == "--title"));
    let progress = world.spawn((
        Name::new("Progress"),
        LanternProgress::default(),
        Persistent,
        Saved,
    ));
    let _ = progress;
    if let Err(error) = engine::flow::load_slot(world, SLOT) {
        debug!(%error, "저장 없음");
    }
    if let Some(flow) = world.resource_mut::<SceneFlow>() {
        flow.load(if title { TITLE_SCENE } else { LEVEL_SCENE });
    }
    if let Some(state) = world.resource_mut::<GameState>() {
        state.set(if title { "title" } else { "play" });
    }
}

/// 상태 전환: 타이틀 → 1단계 → 도착(결과 창) → 다시·타이틀.
fn flow(world: &mut World) {
    let Some(state) = world.resource::<GameState>().cloned() else {
        return;
    };
    if state.just_entered("play") && matches!(state.previous(), "title" | "clear") {
        set_pause(world, Some(false));
        if let Some(flow) = world.resource_mut::<SceneFlow>() {
            flow.change(SceneChange::to(LEVEL_SCENE).fade(0.4));
        }
    }
    if state.just_entered("title") && !state.previous().is_empty() {
        set_pause(world, Some(false));
        if let Some(flow) = world.resource_mut::<SceneFlow>() {
            flow.change(SceneChange::to(TITLE_SCENE).fade(0.4));
        }
    }
    if state.just_entered("clear") {
        record(world);
        if let Some(flow) = world.resource_mut::<SceneFlow>() {
            flow.add(CLEAR_SCENE);
        }
    }
}

/// 도착 기록을 최고 기록에 넣고 저장한다.
fn record(world: &mut World) {
    let Some((coins, time)) = world
        .query::<&LanternPlayer>()
        .next()
        .map(|p| (p.coins, p.time))
    else {
        return;
    };
    for progress in world.query::<&mut LanternProgress>() {
        progress.best_coins = progress.best_coins.max(coins);
        if progress.best_time <= 0.0 || time < progress.best_time {
            progress.best_time = time;
        }
    }
    match save_slot(world, SLOT) {
        Ok(_) => info!(coins, time, "도착 기록 저장"),
        Err(error) => warn!(%error, "기록을 저장하지 못했습니다"),
    }
}

/// 저장된 언어·음량을 적용한다.
fn apply_settings(world: &mut World) {
    let Some(progress) = world.query::<&LanternProgress>().next().cloned() else {
        return;
    };
    if let Some(loc) = world.resource_mut::<Localization>() {
        loc.set_locale(&progress.language);
    }
    if let Some(audio) = world.resource_mut::<AudioSettings>()
        && (audio.master_db - progress.volume_db).abs() > f32::EPSILON
    {
        audio.master_db = progress.volume_db;
    }
}

/// 진행 중인가 (게임 일시정지는 배속 0이라 `time.pause`로 멈춘 디버그 단계 진행과 다르다).
fn playing(state: &GameState, time: &Time) -> bool {
    (state.get().is_empty() || state.is("play")) && time.scale() > 0.0
}

/// 입력 → 캐릭터, 애니메이션 매개변수, 좌우 뒤집기.
fn control(
    time: Res<Time>,
    state: Res<GameState>,
    actions: Res<Actions>,
    mut audio: ResMut<Audio>,
    mut q: Query<(
        &mut CharacterController2d,
        &mut LanternPlayer,
        &mut Sprite,
        &mut SpriteAnimator,
    )>,
) {
    if !playing(&state, &time) {
        return;
    }
    for (c, player, sprite, animator) in &mut q {
        player.time += time.delta_secs();
        let axis = f64::from(actions.axis("left", "right"));
        c.velocity.x = axis * RUN_SPEED;
        if axis.abs() > 0.1 {
            sprite.flip_x = axis < 0.0;
        }
        if actions.just_pressed("jump") {
            if actions.pressed("down") && c.grounded() {
                c.drop_through(0.25);
            } else {
                c.request_jump(JUMP_SPEED);
                if c.grounded() {
                    audio.play("audio/throw.wav");
                }
            }
        }
        if actions.just_released("jump") {
            c.cut_jump(0.5);
        }
        #[expect(clippy::cast_possible_truncation, reason = "애니메이션 매개변수")]
        let speed = (c.velocity.x.abs() / RUN_SPEED) as f32;
        animator.set("speed", speed);
        let air = if c.grounded() {
            0.0
        } else if c.velocity.y > 0.0 {
            1.0
        } else {
            -1.0
        };
        animator.set("air", air);
    }
}

/// 등불지기(2D 뼈대)는 주인공이 40 안이면 손을 흔든다.
fn keeper(
    players: Query<&GlobalTransform, With<LanternPlayer>>,
    mut keepers: Query<(&mut Animator3d, &GlobalTransform), Without<LanternPlayer>>,
) {
    let Some(player) = players.iter().next().map(|g| g.translation) else {
        return;
    };
    for (animator, at) in &mut keepers {
        let near = (player - at.translation).truncate().length() < 40.0;
        animator.set("near", if near { 1.0 } else { 0.0 });
    }
}

/// 순찰: 벽에 닿거나 앞 발밑이 비면 돈다.
fn patrol(
    state: Res<GameState>,
    time: Res<Time>,
    physics: Res<PhysicsWorld>,
    mut q: Query<(
        Entity,
        &mut Patrol,
        &mut CharacterController2d,
        &GlobalTransform,
        &mut Sprite,
    )>,
) {
    if !playing(&state, &time) {
        return;
    }
    for (e, p, c, at, sprite) in &mut q {
        let ahead = at.translation.truncate() + DVec2::new(p.dir * 10.0, 0.0);
        let floor =
            physics.raycast_filtered(ahead, DVec2::NEG_Y, 16.0, &RayFilter::solid_except(e));
        let wall = c.state.on_wall && c.state.wall_normal.x * p.dir < 0.0;
        if c.grounded() && (wall || floor.is_none()) {
            p.dir = -p.dir;
        }
        c.velocity.x = p.dir * p.speed;
        sprite.flip_x = p.dir > 0.0;
    }
}

/// 동전 줍기 (반짝임 효과·소리), 적·가시 피격, 깃발 도착, 떨어짐.
fn touch(world: &mut World) {
    let Some(state) = world.resource::<GameState>().cloned() else {
        return;
    };
    let paused = world.resource::<Time>().is_none_or(|t| t.scale() == 0.0);
    if !(state.get().is_empty() || state.is("play")) || paused {
        return;
    }
    let dt = world.resource::<Time>().map_or(0.0, Time::delta_secs);
    let Some((player, at)) = world
        .query::<(Entity, &LanternPlayer, &GlobalTransform)>()
        .map(|(e, _, g)| (e, g.translation.truncate()))
        .next()
    else {
        return;
    };
    let touching: Vec<Entity> = world
        .resource::<PhysicsWorld>()
        .map_or_else(Vec::new, |p| p.touching(player).map(|(o, _)| o).collect());
    let mut hurt = at.y < FALL_Y;
    for other in touching {
        if world.get::<Pickup>(other).is_some() {
            pick_up(world, player, other);
        } else if world.get::<Hazard>(other).is_some() || world.get::<Patrol>(other).is_some() {
            hurt = true;
        } else if world.get::<Goal>(other).is_some()
            && let Some(state) = world.resource_mut::<GameState>()
        {
            state.set("clear");
        }
    }
    let Some(p) = world.get_mut::<LanternPlayer>(player) else {
        return;
    };
    p.invulnerable = (p.invulnerable - dt).max(0.0);
    let fell = at.y < FALL_Y;
    if p.hearts > 0 && hurt && (p.invulnerable <= 0.0 || fell) {
        damage(world, player, fell);
    }
}

fn pick_up(world: &mut World, player: Entity, coin: Entity) {
    let position = world
        .get::<GlobalTransform>(coin)
        .map_or(DVec3::ZERO, |g| g.translation);
    world.despawn(coin);
    if let Some(p) = world.get_mut::<LanternPlayer>(player) {
        p.coins += 1;
    }
    world.spawn((
        Transform::from_translation(position),
        ParticleEmitter::once("effects/kill.particle.ron"),
    ));
    if let Some(audio) = world.resource_mut::<Audio>() {
        audio.play("audio/kill.wav");
    }
}

/// 목숨 하나를 잃는다. 다 잃으면 처음부터, 떨어졌으면 체크포인트로.
fn damage(world: &mut World, player: Entity, fell: bool) {
    let Some(p) = world.get_mut::<LanternPlayer>(player) else {
        return;
    };
    p.hearts = p.hearts.saturating_sub(1);
    p.invulnerable = 1.2;
    let (dead, checkpoint) = (p.hearts == 0, p.checkpoint);
    warn!(hearts = p.hearts, fell, "주인공 피격");
    if let Some(animator) = world.get_mut::<SpriteAnimator>(player) {
        animator.trigger("hurt");
    }
    for shake in world.query::<&mut CameraShake>() {
        shake.add_trauma(0.5);
    }
    if let Some(audio) = world.resource_mut::<Audio>() {
        audio.play("audio/impact.wav");
    }
    if dead && let Some(flow) = world.resource_mut::<SceneFlow>() {
        flow.change(SceneChange::to(LEVEL_SCENE).fade(0.4));
    }
    if fell || dead {
        if let Some(t) = world.get_mut::<Transform>(player) {
            t.translation.x = checkpoint.x;
            t.translation.y = checkpoint.y;
        }
        if let Some(i) = world.get_mut::<Interpolate>(player) {
            i.teleport();
        }
        if let Some(c) = world.get_mut::<CharacterController2d>(player) {
            c.velocity = DVec2::ZERO;
        }
    } else if let Some(c) = world.get_mut::<CharacterController2d>(player) {
        c.velocity.y = JUMP_SPEED * 0.6;
    }
}

/// 새로 나온 주인공·동전을 준비한다: 체크포인트 = 시작 자리, 동전은 위아래로 흔들린다.
fn prepare(world: &mut World) {
    let fresh: Vec<(Entity, DVec2)> = world
        .query::<(Entity, &LanternPlayer, &Transform)>()
        .filter(|(_, p, _)| p.checkpoint == DVec2::ZERO)
        .map(|(e, _, t)| (e, t.translation.truncate()))
        .collect();
    for (e, at) in fresh {
        if let Some(p) = world.get_mut::<LanternPlayer>(e) {
            p.checkpoint = at;
        }
    }
    let coins: Vec<Entity> = world
        .query_filtered::<Entity, (With<Pickup>, Without<Tween>)>()
        .collect();
    for coin in coins {
        world.insert(
            coin,
            Tween::new(
                TweenTrack::to("Transform.translation.y", [2.0], 0.6)
                    .ease(Ease::InOutSine)
                    .relative()
                    .yoyo()
                    .repeat(-1),
            ),
        );
    }
    let cameras: Vec<Entity> = world
        .query_filtered::<Entity, (With<CameraFollow>, Without<CameraShake>)>()
        .collect();
    for camera in cameras {
        world.insert(camera, CameraShake::default());
    }
}

/// Esc·Start로 일시정지.
fn pause_key(world: &mut World) {
    let pressed = world
        .resource::<Actions>()
        .is_some_and(|a| a.just_pressed("pause"));
    let in_level = world.resource::<GameState>().is_some_and(|s| s.is("play"));
    if pressed && in_level {
        set_pause(world, None);
    }
}

/// lantern 게임 플러그인.
#[derive(Debug, Clone, Copy, Default)]
pub struct LanternPlugin;

impl Plugin for LanternPlugin {
    fn build(&self, app: &mut App) {
        app.register_component::<LanternPlayer>()
            .register_component::<LanternProgress>()
            .register_component::<Patrol>()
            .register_component::<Pickup>()
            .register_component::<Hazard>()
            .register_component::<Goal>()
            .register_command::<PauseCommand>()
            .insert_resource(Localization::with_locale("ko"))
            .insert_resource(
                ActionMap::default()
                    .bind("left", KeyCode::A)
                    .bind("left", KeyCode::ArrowLeft)
                    .bind("right", KeyCode::D)
                    .bind("right", KeyCode::ArrowRight)
                    .bind("down", KeyCode::S)
                    .bind("down", KeyCode::ArrowDown)
                    .bind("jump", KeyCode::Space)
                    .bind("jump", KeyCode::W)
                    .bind("jump", KeyCode::ArrowUp)
                    .bind("pause", KeyCode::Escape)
                    .bind("left", GamepadAxis::LeftStickX.negative())
                    .bind("right", GamepadAxis::LeftStickX.positive())
                    .bind("down", GamepadAxis::LeftStickY.negative())
                    .bind("left", GamepadButton::DPadLeft)
                    .bind("right", GamepadButton::DPadRight)
                    .bind("down", GamepadButton::DPadDown)
                    .bind("jump", GamepadButton::South)
                    .bind("pause", GamepadButton::Start)
                    .deadzone(0.2),
            )
            .add_startup_system(start)
            .add_systems(Stage::Update, flow)
            .add_systems(Stage::Update, apply_settings)
            .add_systems(Stage::Update, pause_key)
            .add_systems(Stage::Update, prepare)
            .add_systems(Stage::Update, control)
            .add_systems(Stage::Update, patrol)
            .add_systems(Stage::Update, keeper)
            .add_systems(Stage::PostUpdate, touch);
    }
}
