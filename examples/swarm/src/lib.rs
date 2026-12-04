//! M6 첫 2D 게임 "swarm": 몰려오는 적을 쏘아 버티는 탑다운 슈팅.

use engine::net::{NetClient, NetServer, Owner, PredictionAppExt, ReplicationAppExt};
use engine::physics::PhysicsWorld;
use engine::prelude::*;
use engine::scene::{TypeRegistry, clear_scene_entities, load_scene_file};
use engine::script::ScriptAppExt;

/// 경기장 크기 (반폭, 반높이).
pub const ARENA: Vec2 = Vec2::new(300.0, 165.0);
/// 충돌 레이어. `director.luau`도 같은 값을 쓴다.
pub mod layers {
    /// 플레이어: 적과만 닿는다
    pub const PLAYER: u32 = 1;
    /// 적: 플레이어·총알과 닿는다 (적끼리는 안 봄)
    pub const ENEMY: u32 = 2;
    /// 총알: 적과만 닿는다
    pub const BULLET: u32 = 4;
}

/// 웨이브 진행 스크립트가 쓰는 씬 파일.
pub const SCENE: &str = "scenes/swarm.scene.ron";

/// 플레이어.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct Player {
    /// 이동 속도 (월드 단위/초)
    pub speed: f32,
    /// 체력 (0이면 게임 오버)
    pub hp: i32,
    /// 점수
    pub score: u32,
    /// 처치 수
    pub kills: u32,
    /// 다음 사격까지 남은 시간 (초)
    pub cooldown: f32,
    /// 피격 후 무적 시간 (초)
    pub invulnerable: f32,
    /// 플레이어 번호 (0 = Player, 1 = Player2)
    pub slot: u32,
}

impl Default for Player {
    fn default() -> Self {
        Self {
            speed: 140.0,
            hp: 5,
            score: 0,
            kills: 0,
            cooldown: 0.0,
            invulnerable: 0.0,
            slot: 0,
        }
    }
}

/// 적.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct Enemy {
    /// 체력
    pub hp: i32,
    /// 이동 속도
    pub speed: f32,
    /// 처치 점수
    pub value: u32,
}

impl Default for Enemy {
    fn default() -> Self {
        Self {
            hp: 1,
            speed: 40.0,
            value: 10,
        }
    }
}

/// 총알.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct Bullet {
    /// 속도 (월드 단위/초)
    pub velocity: Vec2,
    /// 남은 수명 (초)
    pub life: f32,
    /// 쏜 플레이어 번호 ([`Player::slot`])
    pub shooter: u32,
}

/// 웨이브 번호.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct Wave {
    /// 현재 웨이브
    pub number: u32,
}

/// `scripts/chaser.luau`의 Rust 버전 상태.
#[derive(Component, Reflect, Debug, Clone, Default, PartialEq)]
pub struct ChaserBrain {
    /// `on_start`를 실행했는지
    pub started: bool,
    /// 흔들림 위상 (Luau `self.wobble`)
    pub wobble: f64,
}

/// 플레이어 한 명의 이번 프레임 입력 (네트워크로도 보낸다).
#[derive(Component, Reflect, Debug, Clone, Default, PartialEq)]
pub struct SwarmInput {
    /// 이동 방향 (WASD, 길이 1 이하)
    pub movement: Vec2,
    /// 사격 방향 (방향키, 0이면 안 쏨)
    pub aim: Vec2,
    /// 다시 시작 (R을 누른 프레임)
    pub restart: bool,
}

impl SwarmInput {
    /// 키보드 상태에서.
    #[must_use]
    pub fn from_actions(actions: &Actions) -> Self {
        Self {
            movement: actions.vector("left", "right", "down", "up"),
            aim: Vec2::new(
                actions.axis("aim_left", "aim_right"),
                actions.axis("aim_down", "aim_up"),
            )
            .normalize_or_zero(),
            restart: actions.just_pressed("restart"),
        }
    }
}

const BULLET_SPEED: f32 = 320.0;
const FIRE_INTERVAL: f32 = 0.16;
const MUZZLE: f32 = 4.0;
const BULLET_RADIUS: f64 = 2.0;

fn scene_path(world: &World) -> std::path::PathBuf {
    world.resource::<AssetServer>().map_or_else(
        || std::path::PathBuf::from("assets").join(SCENE),
        |assets| assets.path(SCENE),
    )
}

fn load(world: &mut World) {
    let path = scene_path(world);
    match load_scene_file(world, &path) {
        Ok(report) => info!(entities = report.entities.len(), "swarm 씬 로드"),
        Err(error) => {
            error!(%error, "씬 로드 실패");
            request_exit(world, AppExit::Error(3));
        }
    }
}

fn local_input(world: &mut World) {
    if world.contains_resource::<NetServer>() {
        return;
    }
    let Some(input) = world.resource::<Actions>().map(SwarmInput::from_actions) else {
        return;
    };
    let ships: Vec<Entity> = world
        .query_filtered::<Entity, (With<Player>, Without<Owner>)>()
        .collect();
    for ship in ships {
        world.insert(ship, input.clone());
    }
}

fn server_players(world: &mut World) {
    let Some(server) = world.resource::<NetServer>() else {
        return;
    };
    let clients = server.clients();
    let owned: Vec<(Entity, u64)> = world
        .query::<(Entity, &Owner)>()
        .map(|(e, o)| (e, o.client))
        .collect();
    for (ship, client) in &owned {
        if !clients.contains(client) {
            world.remove::<Owner>(*ship);
            world.insert(*ship, SwarmInput::default());
        }
    }
    for client in clients {
        if owned.iter().any(|(_, c)| *c == client) {
            continue;
        }
        let free = world
            .query_filtered::<Entity, (With<Player>, Without<Owner>)>()
            .next();
        let ship = free.or_else(|| clone_player(world));
        if let Some(ship) = ship {
            world.insert(ship, Owner { client });
            info!(client, ship = %ship, "플레이어 배정");
        }
    }
    let owners: Vec<(Entity, u64)> = world
        .query::<(Entity, &Owner)>()
        .map(|(e, o)| (e, o.client))
        .collect();
    for (ship, client) in owners {
        let moves = world
            .resource_mut::<NetServer>()
            .map_or_else(Vec::new, |s| s.take_inputs::<SwarmInput>(client));
        for (_, dt, input) in &moves {
            move_ship(world, ship, input, dt.min(0.1));
        }
        let latest = world
            .resource::<NetServer>()
            .and_then(|s| s.input::<SwarmInput>(client))
            .unwrap_or_default();
        world.insert(ship, latest);
    }
}

fn clone_player(world: &mut World) -> Option<Entity> {
    let template = world.query_filtered::<Entity, With<Player>>().next()?;
    let slot = world
        .query::<&Player>()
        .map(|p| p.slot + 1)
        .max()
        .unwrap_or(1);
    let registry = world.remove_resource::<TypeRegistry>()?;
    let ship = world.spawn_empty();
    for registration in registry.iter() {
        if let Some(value) = registration.value_of(world, template)
            && let Err(error) = registration.insert(world, ship, &value)
        {
            warn!(%error, component = registration.name(), "플레이어 복제 실패");
        }
    }
    world.insert_resource(registry);
    world.insert(ship, Name::new(format!("Player{}", slot + 1)));
    world.insert(
        ship,
        Player {
            slot,
            ..Player::default()
        },
    );
    if let Some(transform) = world.get_mut::<Transform>(ship) {
        transform.translation.x += 30.0 * f64::from(slot);
    }
    if let Some(sprite) = world.get_mut::<Sprite>(ship) {
        sprite.color = Color::rgba(1.0, 0.65, 0.3, 1.0);
    }
    Some(ship)
}

fn steer(world: &mut World) {
    if world.contains_resource::<NetServer>() {
        return;
    }
    let dt = world.resource::<Time>().map_or(0.0, Time::delta_secs);
    let ships: Vec<(Entity, SwarmInput)> = world
        .query::<(Entity, &SwarmInput)>()
        .map(|(e, i)| (e, i.clone()))
        .collect();
    for (ship, input) in ships {
        move_ship(world, ship, &input, dt);
    }
}

/// 이동 한 번. 서버와 클라이언트 예측이 같이 쓴다.
pub fn move_ship(world: &mut World, ship: Entity, input: &SwarmInput, dt: f32) {
    let Some(player) = world.get::<Player>(ship) else {
        return;
    };
    if player.hp <= 0 {
        return;
    }
    let step = input.movement * player.speed * dt;
    if let Some(transform) = world.get_mut::<Transform>(ship) {
        let t = &mut transform.translation;
        t.x = (t.x + f64::from(step.x)).clamp(-f64::from(ARENA.x), f64::from(ARENA.x));
        t.y = (t.y + f64::from(step.y)).clamp(-f64::from(ARENA.y), f64::from(ARENA.y));
    }
}

/// 사격음.
pub const SHOT_SOUND: &str = "audio/shot.wav";
/// 처치음.
pub const KILL_SOUND: &str = "audio/kill.wav";
/// 처치 효과.
pub const KILL_EFFECT: &str = "effects/kill.particle.ron";

fn fire(
    time: Res<Time>,
    commands: &mut Commands,
    mut ships: Query<(&mut Player, &SwarmInput, &Transform)>,
    mut audio: ResMut<Audio>,
) {
    for (player, input, transform) in &mut ships {
        let aim = input.aim;
        player.cooldown = (player.cooldown - time.delta_secs()).max(0.0);
        if player.hp <= 0 || aim == Vec2::ZERO || player.cooldown > 0.0 {
            continue;
        }
        player.cooldown = FIRE_INTERVAL;
        audio.play_with(PlayRequest {
            volume_db: -10.0,
            ..PlayRequest::new(SHOT_SOUND)
        });
        let side = Vec2::new(-aim.y, aim.x) * MUZZLE;
        for offset in [side, -side] {
            let at = transform.translation.truncate() + offset.as_dvec2();
            commands.spawn((
                Name::new("Bullet"),
                Bullet {
                    velocity: aim * BULLET_SPEED,
                    life: 1.2,
                    shooter: player.slot,
                },
                Sprite::color(Color::rgba(1.0, 0.95, 0.5, 1.0), Vec2::new(3.0, 3.0)),
                Transform::from_xyz(at.x, at.y, 1.5),
                Collider::circle(BULLET_RADIUS)
                    .layers(layers::BULLET, layers::ENEMY)
                    .sensor(),
            ));
        }
    }
}

fn bullets(
    time: Res<Time>,
    commands: &mut Commands,
    mut shots: Query<(Entity, &mut Bullet, &mut Transform)>,
) {
    let dt = time.delta_secs();
    for (entity, bullet, transform) in &mut shots {
        transform.translation += (bullet.velocity * dt).as_dvec2().extend(0.0);
        bullet.life -= dt;
        if bullet.life <= 0.0 {
            commands.despawn(entity);
        }
    }
}

// 일부러 남긴 버그: 이미 죽은 적도 다시 맞아 같은 틱의 두 발이 처치를 두 번 센다.
fn hits(
    events: Res<CollisionEvents>,
    commands: &mut Commands,
    mut players: Query<&mut Player>,
    shots: Query<&Bullet>,
    mut enemies: Query<(&mut Enemy, &Transform)>,
    mut audio: ResMut<Audio>,
) {
    let mut spent: Vec<Entity> = Vec::new();
    for hit in &events.started {
        let (shot, target, shooter) = if let Some(b) = shots.get(hit.a) {
            (hit.a, hit.b, b.shooter)
        } else if let Some(b) = shots.get(hit.b) {
            (hit.b, hit.a, b.shooter)
        } else {
            continue;
        };
        if spent.contains(&shot) {
            continue;
        }
        let Some((enemy, at)) = enemies.get_mut(target) else {
            continue;
        };
        spent.push(shot);
        commands.despawn(shot);
        enemy.hp -= 1;
        if enemy.hp <= 0 {
            let Some(player) = players.iter_mut().find(|p| p.slot == shooter) else {
                commands.despawn(target);
                continue;
            };
            player.score += enemy.value;
            player.kills += 1;
            info!(enemy = %target, score = player.score, "적 처치");
            audio.play_with(PlayRequest {
                volume_db: -4.0,
                ..PlayRequest::new(KILL_SOUND)
            });
            commands.spawn((
                Transform::from_translation(at.translation + DVec3::Z),
                ParticleEmitter::once(KILL_EFFECT),
            ));
            commands.despawn(target);
        }
    }
}

fn contact(
    time: Res<Time>,
    physics: Res<PhysicsWorld>,
    mut players: Query<(Entity, &mut Player)>,
    enemies: Query<&Name, With<Enemy>>,
) {
    for (me, player) in &mut players {
        hurt(&time, &physics, &enemies, me, player);
    }
}

fn hurt(
    time: &Time,
    physics: &PhysicsWorld,
    enemies: &Query<&Name, With<Enemy>>,
    me: Entity,
    player: &mut Player,
) {
    player.invulnerable = (player.invulnerable - time.delta_secs()).max(0.0);
    if player.hp <= 0 || player.invulnerable > 0.0 {
        return;
    }
    for (other, _) in physics.touching(me) {
        let Some(name) = enemies.get(other) else {
            continue;
        };
        player.hp -= 1;
        player.invulnerable = 1.0;
        warn!(by = name.as_str(), hp = player.hp, "플레이어 피격");
        if player.hp <= 0 {
            warn!(score = player.score, kills = player.kills, "게임 오버");
        }
        break;
    }
}

fn blink(time: Res<Time>, mut ships: Query<(&Player, &mut Sprite)>) {
    for (player, sprite) in &mut ships {
        let on = player.invulnerable <= 0.0 || (time.elapsed_secs() * 12.0).sin() > 0.0;
        sprite.color.a = if player.hp <= 0 {
            0.25
        } else if on {
            1.0
        } else {
            0.3
        };
    }
}

fn restart(world: &mut World) {
    let over = world.query::<&Player>().all(|p| p.hp <= 0);
    let pressed = world.query::<&SwarmInput>().any(|i| i.restart);
    if !(over && pressed) {
        return;
    }
    if let Some(registry) = world.remove_resource::<TypeRegistry>() {
        let cleared = clear_scene_entities(world, &registry);
        world.insert_resource(registry);
        info!(cleared, "다시 시작");
    }
    let extra: Vec<Entity> = world.query_filtered::<Entity, With<Player>>().collect();
    for ship in extra {
        world.despawn(ship);
    }
    load(world);
}

/// `scripts/chaser.luau`의 Rust 버전: 플레이어 쪽으로 흔들며 다가간다.
pub fn chaser_brain(
    time: Res<Time>,
    players: Query<&Transform, With<Player>>,
    mut chasers: Query<(&mut ChaserBrain, &mut Transform, &Enemy), Without<Player>>,
) {
    let dt = f64::from(time.delta_secs());
    for (brain, transform, enemy) in &mut chasers {
        let here = transform.translation;
        let target = players.iter().map(|t| t.translation).min_by(|a, b| {
            a.distance_squared(here)
                .total_cmp(&b.distance_squared(here))
        });
        if !brain.started {
            brain.started = true;
            brain.wobble = transform.translation.x * 0.1;
        }
        let Some(target) = target else {
            continue;
        };
        let dx = target.x - transform.translation.x;
        let dy = target.y - transform.translation.y;
        let len = (dx * dx + dy * dy).sqrt();
        if len < 1.0 {
            continue;
        }
        let speed = f64::from(enemy.speed);
        brain.wobble += dt * 4.0;
        let side = brain.wobble.sin() * 0.3;
        let (nx, ny) = (dx / len, dy / len);
        transform.translation.x += (nx - ny * side) * speed * dt;
        transform.translation.y += (ny + nx * side) * speed * dt;
    }
}

fn hud(world: &mut World) {
    use engine::ui::{UiContext, egui};
    let Some(ui) = world.resource::<UiContext>().cloned() else {
        return;
    };
    if !ui.is_active() {
        return;
    }
    let player = world.query::<&Player>().next().cloned();
    let wave = world.query::<&Wave>().next().map_or(0, |w| w.number);
    let enemies = world.query::<&Enemy>().count();
    let Some(player) = player else {
        return;
    };
    egui::Area::new(egui::Id::unique("swarm-hud"))
        .fixed_pos(egui::pos2(12.0, 10.0))
        .show(&ui.0, |ui| {
            let text = format!(
                "점수 {}   처치 {}   체력 {}   웨이브 {}   적 {}",
                player.score, player.kills, player.hp, wave, enemies
            );
            ui.label(
                egui::RichText::new(text)
                    .size(18.0)
                    .color(egui::Color32::WHITE),
            );
            if player.hp <= 0 {
                ui.label(
                    egui::RichText::new("게임 오버 — R로 다시 시작")
                        .size(26.0)
                        .color(egui::Color32::from_rgb(255, 120, 90)),
                );
            }
        });
}

fn swarm_actions() -> ActionMap {
    ActionMap::default()
        .bind("left", KeyCode::A)
        .bind("right", KeyCode::D)
        .bind("up", KeyCode::W)
        .bind("down", KeyCode::S)
        .bind("aim_left", KeyCode::ArrowLeft)
        .bind("aim_right", KeyCode::ArrowRight)
        .bind("aim_up", KeyCode::ArrowUp)
        .bind("aim_down", KeyCode::ArrowDown)
        .bind("restart", KeyCode::R)
        .bind("left", GamepadAxis::LeftStickX.negative())
        .bind("right", GamepadAxis::LeftStickX.positive())
        .bind("down", GamepadAxis::LeftStickY.negative())
        .bind("up", GamepadAxis::LeftStickY.positive())
        .bind("aim_left", GamepadAxis::RightStickX.negative())
        .bind("aim_right", GamepadAxis::RightStickX.positive())
        .bind("aim_down", GamepadAxis::RightStickY.negative())
        .bind("aim_up", GamepadAxis::RightStickY.positive())
        .bind("restart", GamepadButton::Start)
}

fn register(app: &mut App) {
    app.register_component::<Player>()
        .register_component::<Enemy>()
        .register_component::<Bullet>()
        .register_component::<Wave>()
        .register_component::<ChaserBrain>();
}

/// 배경 음악 버스는 -6 dB, 효과음이 나는 동안 4 dB 더 줄인다.
fn swarm_buses() -> AudioBuses {
    let mut buses = AudioBuses::default();
    let music = buses.bus("music");
    music.volume_db = -6.0;
    music.duck = Some(Ducking::by("sfx", -4.0));
    buses
}

/// swarm 게임 플러그인 (혼자 하기·서버). `DefaultPlugins` 뒤에 넣는다.
#[derive(Debug, Clone, Copy, Default)]
pub struct SwarmPlugin;

impl Plugin for SwarmPlugin {
    fn build(&self, app: &mut App) {
        register(app);
        app.port_script::<ChaserBrain>("scripts/chaser.luau")
            .add_systems(Stage::Update, chaser_brain)
            .replicate::<Player>()
            .replicate::<Enemy>()
            .replicate::<Bullet>()
            .replicate::<Wave>()
            .insert_resource(swarm_actions())
            .insert_resource(swarm_buses())
            .add_startup_system(load)
            .add_systems(Stage::Update, local_input)
            .add_systems(Stage::Update, server_players)
            .add_systems(Stage::Update, steer)
            .add_systems(Stage::Update, fire)
            .add_systems(Stage::Update, bullets)
            .add_systems(Stage::Update, restart)
            .add_systems(Stage::PostUpdate, hits)
            .add_systems(Stage::PostUpdate, contact)
            .add_systems(Stage::PostUpdate, blink)
            .add_systems(Stage::PostUpdate, hud);
    }
}

/// swarm 클라이언트 플러그인: 입력을 서버로 보내고 복제된 것을 그린다.
#[derive(Debug, Clone, Copy, Default)]
pub struct SwarmClientPlugin;

impl Plugin for SwarmClientPlugin {
    fn build(&self, app: &mut App) {
        register(app);
        app.insert_resource(swarm_actions())
            .add_startup_system(client_scene)
            .add_systems(Stage::Update, send_input)
            .predict::<SwarmInput>(move_ship)
            .add_systems(Stage::PostUpdate, hud);
    }
}

fn client_scene(world: &mut World) {
    load(world);
    let gameplay: Vec<Entity> = world
        .iter_entities()
        .filter(|e| world.has::<Player>(*e) || world.has::<Wave>(*e) || world.has::<Script>(*e))
        .collect();
    for entity in gameplay {
        world.despawn(entity);
    }
}

fn send_input(world: &mut World) {
    let Some(input) = world.resource::<Actions>().map(SwarmInput::from_actions) else {
        return;
    };
    let dt = world.resource::<Time>().map_or(0.0, Time::delta_secs);
    if let Some(client) = world.resource_mut::<NetClient>() {
        client.set_input(&input, dt);
    }
}
