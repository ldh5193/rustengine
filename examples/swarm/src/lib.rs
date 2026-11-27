//! M6 첫 2D 게임 "swarm": 몰려오는 적을 쏘아 버티는 탑다운 슈팅.
//!
//! | 부분 | 언어 | 파일 |
//! |---|---|---|
//! | 플레이어 이동·사격, 총알, 맞히기(충돌 이벤트), 점수, 재시작, HUD | Rust | 이 파일 |
//! | 충돌 판정 | 엔진 2D 물리 (`Collider` + `CollisionEvents`, M7) | — |
//! | 웨이브 진행 (`wait()` 코루틴) | Luau | `assets/scripts/director.luau` |
//! | 추격자 | Luau → **Rust로 승격** ([`ChaserBrain`], `port_difftest`로 동등성 확인) | `assets/scripts/chaser.luau` |
//! | 공전자 (플레이어 둘레를 돌며 좁혀 옴, 맞으면 `on_collision_start`로 번쩍) | Luau | `assets/scripts/orbiter.luau` |
//!
//! 2인 플레이 (M8): 같은 [`SwarmPlugin`]이 서버가 되고([`NetServer`] 리소스), 클라이언트는 [`SwarmClientPlugin`].
//! 입력은 플레이어 엔티티의 [`SwarmInput`]으로 들어간다 — 혼자 하기는 키보드에서, 서버는 클라이언트가 보낸 입력에서
//! (UE: `PlayerController`가 빙의한 `Pawn`에 입력). 첫 클라이언트는 씬의 Player를, 둘째는 복제본 Player2를 맡는다.
//!
//! 일부러 남긴 버그 (M6 "기록 재생으로 버그 재현" 시나리오): 총알 두 발이 **같은 프레임에** 한 적을 맞히면
//! 점수가 두 번 오른다 ([`hits`] 참고). 드물게 일어나서 눈으로는 잡기 어렵다 → 저널을 재생해 그 프레임을 찾는다.

use engine::net::{NetClient, NetServer, Owner, PredictionAppExt, ReplicationAppExt};
use engine::physics::PhysicsWorld;
use engine::prelude::*;
use engine::scene::{TypeRegistry, clear_scene_entities, load_scene_file};
use engine::script::ScriptAppExt;

/// 경기장 크기 (반폭, 반높이). 카메라 zoom 2 → 1280×720 창에 640×360 월드 단위.
pub const ARENA: Vec2 = Vec2::new(300.0, 165.0);
/// 충돌 레이어 (UE의 Object Type). 적의 콜라이더는 `director.luau`가 같은 값으로 만든다.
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
    /// 플레이어 번호 (0 = 씬의 Player, 1 = Player2). 총알 점수가 이 번호로 간다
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

/// 적 (움직임은 스크립트나 승격된 Rust 시스템이 맡는다).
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

/// 웨이브 번호 (director.luau가 쓰고 HUD가 읽는다).
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct Wave {
    /// 현재 웨이브
    pub number: u32,
}

/// `scripts/chaser.luau`의 Rust 버전 (M6 승격). 엔티티별 상태 = Luau의 `self.wobble`.
#[derive(Component, Reflect, Debug, Clone, Default, PartialEq)]
pub struct ChaserBrain {
    /// `on_start`를 실행했는지
    pub started: bool,
    /// 흔들림 위상 (Luau `self.wobble`)
    pub wobble: f64,
}

/// 플레이어 한 명의 이번 프레임 입력 (네트워크로 보내는 값이기도 하다 — UE의 입력 벡터 + 버튼).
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
            movement: Vec2::new(actions.axis("left", "right"), actions.axis("down", "up"))
                .normalize_or_zero(),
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
/// 쌍발 총구 간격 (진행 방향에 수직)
const MUZZLE: f32 = 4.0;
/// 총알 판정 반지름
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

/// 혼자 하기: 키보드 입력을 (네트워크 소유자가 없는) 플레이어에게. 서버에서는 하지 않는다.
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

/// 서버: 클라이언트마다 플레이어를 맡기고 (첫째 = 씬의 Player, 둘째부터 복제본), 받은 입력을 넣는다.
fn server_players(world: &mut World) {
    let Some(server) = world.resource::<NetServer>() else {
        return;
    };
    let clients = server.clients();
    // 끊긴 클라이언트의 플레이어는 주인 없음으로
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
        // 이동: 받은 입력을 순서대로 모두 (클라이언트 예측과 같은 계산), 사격·재시작: 최신 입력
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

/// 씬의 플레이어를 본떠 다음 번호의 플레이어를 만든다 (색만 다르게).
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
    // 이름은 복사한 뒤에 (스크립트가 `world.find("Player")`로 첫 플레이어를 찾는다)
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
        sprite.color = Color::rgba(1.0, 0.65, 0.3, 1.0); // 주황 (초록 슬라임과 구분)
    }
    Some(ship)
}

/// WASD로 움직인다. 경기장 밖으로는 못 나간다.
/// 혼자 하기의 플레이어 (서버에서는 클라이언트 입력을 받은 순서대로 [`move_ship`]한다).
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

/// 이동 한 번. 서버(받은 입력마다)와 클라이언트 예측이 **같은 함수**를 쓴다 → 같은 입력이면 같은 결과.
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

/// 사격음 (M11, M6 부족한 점 #11).
pub const SHOT_SOUND: &str = "audio/shot.wav";
/// 처치음.
pub const KILL_SOUND: &str = "audio/kill.wav";

/// 방향키로 그 방향에 쌍발 사격.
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

/// 총알 이동과 수명.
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

/// 총알이 적을 맞힌다: 이번 프레임에 "닿기 시작한" 총알-적 쌍 (엔진 충돌 이벤트, UE `OnBeginOverlap`).
///
/// **일부러 남긴 버그**: 이미 체력이 0이 된 적도 다시 맞는다. 쌍발 두 발이 같은 틱에 체력 1짜리 적에
/// 닿으면 이벤트가 두 개 오고 "처치"가 두 번 일어나 점수·처치 수가 두 배로 오른다.
/// 고치려면 맞히기 전에 `enemy.hp > 0`을 확인한다.
fn hits(
    events: Res<CollisionEvents>,
    commands: &mut Commands,
    mut players: Query<&mut Player>,
    shots: Query<&Bullet>,
    mut enemies: Query<&mut Enemy>,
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
        // 총알 한 발은 적 하나만 (두 적에 동시에 닿아도)
        if spent.contains(&shot) {
            continue;
        }
        let Some(enemy) = enemies.get_mut(target) else {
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
            commands.despawn(target);
        }
    }
}

/// 적이 플레이어에 닿아 있으면 체력이 준다 (맞은 뒤 1초 무적). 엔진이 유지하는 "닿아 있는 쌍" 목록을 본다
/// (UE `GetOverlappingActors`) — 무적이 끝났을 때 계속 붙어 있던 적도 다시 때린다.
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

/// 무적 중에는 깜빡인다.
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

/// 게임 오버 뒤 R: 씬을 처음 상태로 다시 불러온다 (스크립트 상태도 새로).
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
    // 씬 밖에서 만든 플레이어(Player2 ...)도 지운다 → 다음 프레임에 다시 배정
    let extra: Vec<Entity> = world.query_filtered::<Entity, With<Player>>().collect();
    for ship in extra {
        world.despawn(ship);
    }
    load(world);
}

/// `scripts/chaser.luau`의 Rust 버전 (M6 승격, `port.skeleton` 골격에서 이식).
/// 플레이어 쪽으로 다가오며 진행 방향에 수직으로 살짝 흔든다. Luau와 같은 값이 나오도록 f64로 계산한다.
///
/// 플레이어 `Transform`(읽기)과 추격자 `Transform`(쓰기)을 한 시스템에서 쓴다. 추격자 쿼리에
/// `Without<Player>`가 있어 두 쿼리가 같은 엔티티를 고를 수 없으므로 매개변수 충돌이 아니다 (M7 A0).
pub fn chaser_brain(
    time: Res<Time>,
    players: Query<&Transform, With<Player>>,
    mut chasers: Query<(&mut ChaserBrain, &mut Transform, &Enemy), Without<Player>>,
) {
    let dt = f64::from(time.delta_secs());
    for (brain, transform, enemy) in &mut chasers {
        // 가장 가까운 플레이어 (혼자 하기에서는 Luau `world.find("Player")`와 같다)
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

/// HUD (창 모드에서만 보임): 점수·체력·웨이브. 게임 오버면 안내.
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
}

/// 서버와 클라이언트가 **같게** 등록해야 하는 컴포넌트 (복제 사전이 같아야 한다).
fn register(app: &mut App) {
    app.register_component::<Player>()
        .register_component::<Enemy>()
        .register_component::<Bullet>()
        .register_component::<Wave>()
        .register_component::<ChaserBrain>();
}

/// swarm 게임: 컴포넌트 등록, 입력 매핑, 씬 로드, 시스템. `DefaultPlugins` 뒤에 넣는다.
///
/// 혼자 하기와 **서버**가 같은 플러그인이다: `NetServer` 리소스가 있으면 플레이어·적·총알·웨이브를 복제한다.
#[derive(Debug, Clone, Copy, Default)]
pub struct SwarmPlugin;

impl Plugin for SwarmPlugin {
    fn build(&self, app: &mut App) {
        register(app);
        // 승격: chaser.luau가 붙은 엔티티는 Rust 시스템이 돌린다 (Luau 스크립트는 Update 맨 앞 → 이것도 먼저 등록)
        app.port_script::<ChaserBrain>("scripts/chaser.luau")
            .add_systems(Stage::Update, chaser_brain)
            .replicate::<Player>()
            .replicate::<Enemy>()
            .replicate::<Bullet>()
            .replicate::<Wave>()
            .insert_resource(swarm_actions())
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

/// swarm **클라이언트** (M8): 게임 규칙은 돌리지 않는다. 키보드 입력을 서버로 보내고, 서버가 보낸 것을 그린다.
/// 씬에서 배경·카메라만 쓴다 (플레이어·웨이브·스크립트는 서버 것이 복제되어 온다). N3에서 내 캐릭터 예측이 더해진다.
#[derive(Debug, Clone, Copy, Default)]
pub struct SwarmClientPlugin;

impl Plugin for SwarmClientPlugin {
    fn build(&self, app: &mut App) {
        register(app);
        app.insert_resource(swarm_actions())
            .add_startup_system(client_scene)
            .add_systems(Stage::Update, send_input)
            // 내 플레이어는 입력 즉시 움직이고, 서버 값과 어긋나면 고친다 (서버와 같은 move_ship)
            .predict::<SwarmInput>(move_ship)
            .add_systems(Stage::PostUpdate, hud);
    }
}

/// 클라이언트 씬: 배경·카메라만 남긴다.
/// (서버 시간 `dt.min(0.1)`: 클라이언트가 보낸 프레임 시간은 믿지 않고 상한을 둔다 — 빨리 움직이기 치트 방지)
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

/// 클라이언트: 키보드 입력을 서버로.
fn send_input(world: &mut World) {
    let Some(input) = world.resource::<Actions>().map(SwarmInput::from_actions) else {
        return;
    };
    let dt = world.resource::<Time>().map_or(0.0, Time::delta_secs);
    if let Some(client) = world.resource_mut::<NetClient>() {
        client.set_input(&input, dt);
    }
}
