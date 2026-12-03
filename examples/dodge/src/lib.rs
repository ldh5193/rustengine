//! M3/M4 데모 게임 "dodge"의 게임 로직.

use engine::prelude::*;
use engine::scene::load_scene_file;

/// 플레이어가 조종하는 우주선.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct Player {
    /// 이동 속도 (월드 단위/초)
    pub speed: f32,
    /// 모은 동전
    pub coins: u32,
    /// 맞은 횟수
    pub hits: u32,
}

impl Default for Player {
    fn default() -> Self {
        Self {
            speed: 90.0,
            coins: 0,
            hits: 0,
        }
    }
}

/// 플레이어를 쫓아오는 적.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct Chaser {
    /// 쫓는 속도 (월드 단위/초)
    pub speed: f32,
}

/// 먹으면 사라지는 동전.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct Coin;

#[derive(Debug, Default)]
struct HitCooldown(f32);

const TOUCH: f64 = 12.0;

/// 게임 오버가 되는 피격 수 (HUD 막대의 끝).
pub const MAX_HITS: u32 = 10;
/// 타이틀 씬.
pub const TITLE_SCENE: &str = "scenes/dodge_title.scene.ron";
/// 게임 씬.
pub const GAME_SCENE: &str = "scenes/dodge.scene.ron";
/// 게임 오버 때 덧붙이는 씬.
pub const OVER_SCENE: &str = "scenes/dodge_over.scene.ron";

/// `--title`이면 타이틀부터, 아니면 바로 게임.
fn start(world: &mut World) {
    let title = world
        .resource::<AppArgs>()
        .is_some_and(|a| a.rest.iter().any(|r| r == "--title"));
    if title {
        if let Some(flow) = world.resource_mut::<SceneFlow>() {
            flow.load(TITLE_SCENE);
        }
        if let Some(state) = world.resource_mut::<GameState>() {
            state.set("title");
        }
        return;
    }
    load(world);
    if let Some(state) = world.resource_mut::<GameState>() {
        state.set("play");
    }
}

/// 상태 전환: 타이틀 → 게임, 피격 `MAX_HITS` → 게임 오버(결과 창 덧붙이기) → 다시.
fn flow(world: &mut World) {
    let Some(state) = world.resource::<GameState>().cloned() else {
        return;
    };
    if state.just_entered("play") {
        match state.previous() {
            "title" => {
                if let Some(flow) = world.resource_mut::<SceneFlow>() {
                    flow.load(GAME_SCENE);
                }
            }
            "over" => {
                if let Some(flow) = world.resource_mut::<SceneFlow>() {
                    flow.unload(OVER_SCENE);
                }
                reset(world);
            }
            _ => {}
        }
    }
    if state.just_entered("over")
        && let Some(flow) = world.resource_mut::<SceneFlow>()
    {
        flow.add(OVER_SCENE);
    }
    let dead = world.query::<&Player>().any(|p| p.hits >= MAX_HITS);
    if state.is("play")
        && dead
        && let Some(state) = world.resource_mut::<GameState>()
    {
        state.set("over");
    }
}

/// 게임이 진행 중인지 (흐름을 쓰지 않으면 늘 진행).
fn playing(state: &GameState) -> bool {
    state.get().is_empty() || state.is("play")
}

fn load(world: &mut World) {
    let path = world.resource::<AssetServer>().map_or_else(
        || std::path::PathBuf::from("assets/scenes/dodge.scene.ron"),
        |assets| assets.path("scenes/dodge.scene.ron"),
    );
    match load_scene_file(world, &path) {
        Ok(report) => info!(entities = report.entities.len(), "dodge 씬 로드"),
        Err(error) => {
            error!(%error, "씬 로드 실패");
            request_exit(world, AppExit::Error(3));
        }
    }
}

fn steer(
    time: Res<Time>,
    state: Res<GameState>,
    actions: Res<Actions>,
    mut ships: Query<(&Player, &mut Transform, &mut SpriteAnimator)>,
) {
    if !playing(&state) {
        return;
    }
    let dir = actions.vector("left", "right", "down", "up");
    for (player, transform, animator) in &mut ships {
        let step = dir * player.speed * time.delta_secs();
        transform.translation += DVec3::new(f64::from(step.x), f64::from(step.y), 0.0);
        transform.rotation = Quat::from_rotation_z(-dir.x * 0.35);
        animator.set("speed", dir.length());
    }
}

fn chase(
    time: Res<Time>,
    state: Res<GameState>,
    players: Query<&GlobalTransform, With<Player>>,
    mut chasers: Query<(&Chaser, &mut Transform)>,
) {
    if !playing(&state) {
        return;
    }
    let Some(target) = players.single() else {
        return;
    };
    for (chaser, transform) in &mut chasers {
        let to = (target.translation - transform.translation).truncate();
        if to.length() > 1.0 {
            let step = to.normalize() * f64::from(chaser.speed * time.delta_secs());
            transform.translation += step.extend(0.0);
        }
    }
}

fn touch(
    time: Res<Time>,
    state: Res<GameState>,
    commands: &mut Commands,
    mut cooldown: ResMut<HitCooldown>,
    mut players: Query<(Entity, &mut Player, &GlobalTransform, &mut SpriteAnimator)>,
    coins: Query<(Entity, &GlobalTransform, &Name), With<Coin>>,
    chasers: Query<(&GlobalTransform, &Name), With<Chaser>>,
) {
    if !playing(&state) {
        return;
    }
    cooldown.0 = (cooldown.0 - time.delta_secs()).max(0.0);
    let Some((ship, player, at, animator)) = players.single_mut() else {
        return;
    };
    for (coin, position, name) in &coins {
        if (position.translation - at.translation).truncate().length() < TOUCH {
            player.coins += 1;
            info!(coin = name.as_str(), total = player.coins, "동전 획득");
            commands.despawn(coin);
        }
    }
    if cooldown.0 > 0.0 {
        return;
    }
    for (position, name) in &chasers {
        if (position.translation - at.translation).truncate().length() < TOUCH {
            player.hits += 1;
            cooldown.0 = 1.0;
            warn!(by = name.as_str(), hits = player.hits, "플레이어 피격");
            commands.insert(ship, hit_flash());
            animator.trigger("hit");
            break;
        }
    }
}

/// 피격 깜박임: 빨갛게 됐다가 돌아온다 (두 번).
fn hit_flash() -> Tween {
    Tween::new(
        TweenTrack::to("Sprite.color", [1.0, 0.25, 0.25, 1.0], 0.08)
            .from([1.0, 1.0, 1.0, 1.0])
            .ease(Ease::Linear)
            .yoyo()
            .repeat(3)
            .named("hit"),
    )
}

fn show_touch_radius(
    keys: Res<Keys>,
    mut draw: ResMut<DebugDraw>,
    things: Query<&GlobalTransform, With<Chaser>>,
    mut visible: ResMut<ShowRadius>,
) {
    if keys.just_pressed(KeyCode::F3) {
        visible.0 = !visible.0;
    }
    if visible.0 {
        for t in &things {
            draw.circle(t.translation.truncate(), TOUCH, Color::RED);
        }
    }
}

#[derive(Debug, Default)]
struct ShowRadius(bool);

const START: DVec3 = DVec3::new(0.0, -60.0, 2.0);

/// 처음부터: 동전·피격 수를 0으로, 우주선을 처음 자리로.
#[derive(Reflect, Default)]
pub struct DodgeReset;

impl Command for DodgeReset {
    const NAME: &'static str = "dodge.reset";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        Ok(json!({ "reset": reset(ctx.world) }))
    }
}

fn reset(world: &mut World) -> usize {
    let mut reset = 0;
    for (player, transform) in world.query::<(&mut Player, &mut Transform)>() {
        player.coins = 0;
        player.hits = 0;
        transform.translation = START;
        reset += 1;
    }
    info!(players = reset, "처음부터");
    reset
}

/// dodge 게임 플러그인. `DefaultPlugins` 뒤에 넣는다.
#[derive(Debug, Clone, Copy, Default)]
pub struct DodgePlugin;

impl Plugin for DodgePlugin {
    fn build(&self, app: &mut App) {
        app.register_component::<Player>()
            .register_component::<Chaser>()
            .register_component::<Coin>()
            .insert_resource(
                ActionMap::default()
                    .bind("left", KeyCode::A)
                    .bind("left", KeyCode::ArrowLeft)
                    .bind("right", KeyCode::D)
                    .bind("right", KeyCode::ArrowRight)
                    .bind("up", KeyCode::W)
                    .bind("up", KeyCode::ArrowUp)
                    .bind("down", KeyCode::S)
                    .bind("down", KeyCode::ArrowDown)
                    .bind("left", GamepadAxis::LeftStickX.negative())
                    .bind("right", GamepadAxis::LeftStickX.positive())
                    .bind("down", GamepadAxis::LeftStickY.negative())
                    .bind("up", GamepadAxis::LeftStickY.positive())
                    .bind("left", GamepadButton::DPadLeft)
                    .bind("right", GamepadButton::DPadRight)
                    .bind("down", GamepadButton::DPadDown)
                    .bind("up", GamepadButton::DPadUp),
            )
            .register_command::<DodgeReset>()
            .insert_resource(HitCooldown::default())
            .insert_resource(ShowRadius::default())
            .add_startup_system(start)
            .add_systems(Stage::Update, flow)
            .add_systems(Stage::Update, steer)
            .add_systems(Stage::Update, chase)
            .add_systems(Stage::Update, show_touch_radius)
            .add_systems(Stage::PostUpdate, touch);
    }
}
