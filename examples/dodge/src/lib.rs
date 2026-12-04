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

/// 타이틀 설정 메뉴 값 (`Persistent` 엔티티 "Settings", 게임 씬까지 남는다).
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct DodgeSettings {
    /// 마스터 음량 (dB)
    pub volume_db: f32,
    /// 맞으면 카메라를 흔든다
    pub shake: bool,
    /// 난이도 0 쉬움, 1 보통, 2 어려움 (추격 속도 배율)
    pub difficulty: u32,
    /// 언어 (문자열 표 이름: 한국어, English)
    pub language: String,
}

impl Default for DodgeSettings {
    fn default() -> Self {
        Self {
            volume_db: 0.0,
            shake: true,
            difficulty: 1,
            language: "한국어".to_owned(),
        }
    }
}

/// 설정의 언어를 다국어 로캘에 맞춘다.
fn apply_language(world: &mut World) {
    let Some(language) = world
        .query::<&DodgeSettings>()
        .next()
        .map(|s| s.language.clone())
    else {
        return;
    };
    if let Some(loc) = world.resource_mut::<Localization>() {
        loc.set_locale(&language);
    }
}

impl DodgeSettings {
    /// 난이도별 추격 속도 배율.
    #[must_use]
    pub fn chase_scale(&self) -> f32 {
        match self.difficulty {
            0 => 0.7,
            2 => 1.4,
            _ => 1.0,
        }
    }
}

/// 먹으면 사라지는 동전.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct Coin;

/// 피격 무적 시간과 이번 프레임 피격 여부.
#[derive(Debug, Default)]
struct HitCooldown {
    left: f32,
    just_hit: bool,
}

const TOUCH: f64 = 12.0;

/// 게임 오버가 되는 피격 수 (HUD 막대의 끝).
pub const MAX_HITS: u32 = 10;
/// 타이틀 씬.
pub const TITLE_SCENE: &str = "scenes/dodge_title.scene.ron";
/// 게임 씬.
pub const GAME_SCENE: &str = "scenes/dodge.scene.ron";
/// 씬을 바꾸는 동안 덧붙이는 로딩 화면.
pub const LOADING_SCENE: &str = "scenes/dodge_loading.scene.ron";
/// 저장 파일 버전 (1 → 2: `DodgeSettings.volume`이 `volume_db`로).
pub const SAVE_VERSION: u32 = 2;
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
                    flow.change(
                        SceneChange::to(GAME_SCENE)
                            .fade(0.5)
                            .background(Some(LOADING_SCENE))
                            .min_screen(0.4),
                    );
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
    settings: Query<&DodgeSettings>,
    mut chasers: Query<(&Chaser, &mut Transform)>,
) {
    if !playing(&state) {
        return;
    }
    let Some(target) = players.single() else {
        return;
    };
    let scale = settings
        .iter()
        .next()
        .map_or(1.0, DodgeSettings::chase_scale);
    for (chaser, transform) in &mut chasers {
        let to = (target.translation - transform.translation).truncate();
        if to.length() > 1.0 {
            let step = to.normalize() * f64::from(chaser.speed * scale * time.delta_secs());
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
    cooldown.left = (cooldown.left - time.delta_secs()).max(0.0);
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
    if cooldown.left > 0.0 {
        return;
    }
    for (position, name) in &chasers {
        if (position.translation - at.translation).truncate().length() < TOUCH {
            player.hits += 1;
            cooldown.left = 1.0;
            warn!(by = name.as_str(), hits = player.hits, "플레이어 피격");
            commands.insert(ship, hit_flash());
            animator.trigger("hit");
            cooldown.just_hit = true;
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

/// 맞았고 설정이 켜져 있으면 카메라를 흔든다.
fn shake_on_hit(world: &mut World) {
    let hit = world
        .resource_mut::<HitCooldown>()
        .is_some_and(|h| std::mem::take(&mut h.just_hit));
    let enabled = world
        .query::<&DodgeSettings>()
        .next()
        .is_none_or(|s| s.shake);
    if !hit || !enabled {
        return;
    }
    let cameras: Vec<Entity> = world.query_filtered::<Entity, With<Camera2d>>().collect();
    for camera in cameras {
        if !world.has::<CameraShake>(camera) {
            world.insert(camera, CameraShake::default());
        }
        if let Some(shake) = world.get_mut::<CameraShake>(camera) {
            shake.add_trauma(0.6);
        }
    }
}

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
            .register_component::<DodgeSettings>()
            .insert_resource(Localization::with_locale("ko"))
            .insert_resource(SaveVersion::new(SAVE_VERSION).migrate(1, |doc| {
                doc.rename_field("DodgeSettings", "volume", "volume_db");
                Ok(())
            }))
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
            .add_systems(Stage::PostUpdate, touch)
            .add_systems(Stage::PostUpdate, shake_on_hit)
            .add_systems(Stage::Update, apply_language);
    }
}
