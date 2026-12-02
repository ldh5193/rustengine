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
    actions: Res<Actions>,
    mut ships: Query<(&Player, &mut Transform, &mut SpriteAnimator)>,
) {
    let dir =
        Vec2::new(actions.axis("left", "right"), actions.axis("down", "up")).normalize_or_zero();
    for (player, transform, animator) in &mut ships {
        let step = dir * player.speed * time.delta_secs();
        transform.translation += DVec3::new(f64::from(step.x), f64::from(step.y), 0.0);
        transform.rotation = Quat::from_rotation_z(-dir.x * 0.35);
        animator.play(if dir == Vec2::ZERO { "idle" } else { "thrust" });
    }
}

fn chase(
    time: Res<Time>,
    players: Query<&GlobalTransform, With<Player>>,
    mut chasers: Query<(&Chaser, &mut Transform)>,
) {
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
    commands: &mut Commands,
    mut cooldown: ResMut<HitCooldown>,
    mut players: Query<(&mut Player, &GlobalTransform)>,
    coins: Query<(Entity, &GlobalTransform, &Name), With<Coin>>,
    chasers: Query<(&GlobalTransform, &Name), With<Chaser>>,
) {
    cooldown.0 = (cooldown.0 - time.delta_secs()).max(0.0);
    let Some((player, at)) = players.single_mut() else {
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
            break;
        }
    }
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
        let mut reset = 0;
        for (player, transform) in ctx.world.query::<(&mut Player, &mut Transform)>() {
            player.coins = 0;
            player.hits = 0;
            transform.translation = START;
            reset += 1;
        }
        info!(players = reset, "처음부터");
        Ok(json!({ "reset": reset }))
    }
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
                    .bind("down", KeyCode::ArrowDown),
            )
            .register_command::<DodgeReset>()
            .insert_resource(HitCooldown::default())
            .insert_resource(ShowRadius::default())
            .add_startup_system(load)
            .add_systems(Stage::Update, steer)
            .add_systems(Stage::Update, chase)
            .add_systems(Stage::Update, show_touch_radius)
            .add_systems(Stage::PostUpdate, touch);
    }
}
