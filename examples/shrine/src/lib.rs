//! M52 3D 검증 게임 "shrine": 골짜기에 흩어진 불씨 셋을 골렘을 피하거나 베어 내며 모아 가운데 사당에 가져간다.

use engine::command::{Access, Command, CommandContext, CommandError, Json, json};
use engine::flow::save_slot;
use engine::prelude::*;

/// 주인공 상태 (HUD 바인딩 `Player:Hero.*`).
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct Hero {
    /// 체력
    pub hp: u32,
    /// 모은 불씨
    pub embers: u32,
    /// 이번 판 시간 (초)
    pub time: f32,
    /// 남은 무적 시간
    pub invulnerable: f32,
    /// 다음 공격까지
    pub cooldown: f32,
    /// 걷기 속도 (m/s)
    pub walk: f32,
    /// 달리기 속도 (m/s)
    pub run: f32,
}

impl Default for Hero {
    fn default() -> Self {
        Self {
            hp: 5,
            embers: 0,
            time: 0.0,
            invulnerable: 0.0,
            cooldown: 0.0,
            walk: 3.0,
            run: 6.5,
        }
    }
}

/// 저장하는 진행·설정 (`Persistent` 엔티티 "Progress").
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct ShrineProgress {
    /// 최고 시간 (초, 0 = 기록 없음)
    pub best_time: f32,
    /// 깬 횟수
    pub clears: u32,
    /// 마스터 음량 (dB)
    pub volume_db: f32,
    /// 언어
    pub language: String,
}

impl Default for ShrineProgress {
    fn default() -> Self {
        Self {
            best_time: 0.0,
            clears: 0,
            volume_db: 0.0,
            language: "한국어".to_owned(),
        }
    }
}

/// 주인공을 쫓는 골렘. 집에서 `aggro` 안에 주인공이 오면 쫓고, 멀어지면 돌아간다.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct Golem {
    /// 체력
    pub hp: u32,
    /// 쫓기 시작하는 거리 (m)
    pub aggro: f32,
    /// 집 (처음 자리, 0이면 시작할 때 정함)
    pub home: Vec3,
    /// 다음 타격까지
    #[reflect(skip)]
    pub cooldown: f32,
}

impl Default for Golem {
    fn default() -> Self {
        Self {
            hp: 3,
            aggro: 12.0,
            home: Vec3::ZERO,
            cooldown: 0.0,
        }
    }
}

/// 주울 수 있는 불씨.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct Ember;

/// 불씨를 모두 모아 오면 끝나는 사당.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct Shrine;

/// 타이틀 씬.
pub const TITLE_SCENE: &str = "scenes/shrine_title.scene.ron";
/// 골짜기 씬.
pub const LEVEL_SCENE: &str = "scenes/shrine_1.scene.ron";
/// 다 모으고 사당에 오면 덧붙이는 결과 창.
pub const CLEAR_SCENE: &str = "scenes/shrine_clear.scene.ron";
/// 저장 슬롯.
pub const SLOT: &str = "shrine";
/// 불씨 수.
pub const EMBERS: u32 = 3;
/// 줍는 거리 (m).
pub const PICK_RANGE: f64 = 1.5;
/// 칼이 닿는 거리 (m).
pub const SWORD_RANGE: f64 = 2.2;
/// 골렘이 때리는 거리 (m).
pub const GOLEM_REACH: f64 = 1.3;
/// 사당에 닿았다고 보는 거리 (m).
pub const SHRINE_RANGE: f64 = 3.0;

/// 일시정지를 켜고 끈다 (메뉴 버튼·Esc·Start와 같은 경로).
#[derive(Reflect, Default)]
struct PauseCommand {
    /// 멈춤 여부 (빼면 뒤집기)
    paused: Option<bool>,
}

impl Command for PauseCommand {
    const NAME: &'static str = "shrine.pause";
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

/// `--title`이면 타이틀부터, 아니면 바로 골짜기.
fn start(world: &mut World) {
    let title = world
        .resource::<AppArgs>()
        .is_some_and(|a| a.rest.iter().any(|r| r == "--title"));
    world.spawn((
        Name::new("Progress"),
        ShrineProgress::default(),
        Persistent,
        Saved,
    ));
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

/// 상태 전환: 타이틀 → 골짜기 → 결과 창 → 다시·타이틀.
fn flow(world: &mut World) {
    let Some(state) = world.resource::<GameState>().cloned() else {
        return;
    };
    let change = |world: &mut World, scene: &str| {
        set_pause(world, Some(false));
        if let Some(flow) = world.resource_mut::<SceneFlow>() {
            flow.change(SceneChange::to(scene).fade(0.4));
        }
    };
    if state.just_entered("play") && matches!(state.previous(), "title" | "clear") {
        change(world, LEVEL_SCENE);
    }
    if state.just_entered("title") && !state.previous().is_empty() {
        change(world, TITLE_SCENE);
    }
    if state.just_entered("clear") {
        record(world);
        if let Some(flow) = world.resource_mut::<SceneFlow>() {
            flow.add(CLEAR_SCENE);
        }
    }
}

/// 깬 기록을 최고 기록에 넣고 저장한다.
fn record(world: &mut World) {
    let Some(time) = world.query::<&Hero>().next().map(|h| h.time) else {
        return;
    };
    for progress in world.query::<&mut ShrineProgress>() {
        progress.clears += 1;
        if progress.best_time <= 0.0 || time < progress.best_time {
            progress.best_time = time;
        }
    }
    match save_slot(world, SLOT) {
        Ok(_) => info!(time, "사당 도착 기록 저장"),
        Err(error) => warn!(%error, "기록을 저장하지 못했습니다"),
    }
}

/// 저장된 언어·음량을 적용한다.
fn apply_settings(world: &mut World) {
    let Some(progress) = world.query::<&ShrineProgress>().next().cloned() else {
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

/// 진행 중인가 (게임 일시정지 = 배속 0).
fn playing(world: &World) -> bool {
    let state = world
        .resource::<GameState>()
        .is_none_or(|s| s.get().is_empty() || s.is("play"));
    state && world.resource::<Time>().is_some_and(|t| t.scale() > 0.0)
}

/// 입력 → 카메라 기준 이동·회전, 공격, 애니메이션.
fn control(world: &mut World) {
    if !playing(world) {
        return;
    }
    let Some(actions) = world.resource::<Actions>().cloned() else {
        return;
    };
    let dt = world.resource::<Time>().map_or(0.0, Time::delta_secs);
    let basis = world
        .query::<&CameraFollow3d>()
        .next()
        .map_or((Vec3::NEG_Z, Vec3::X), CameraFollow3d::move_basis);
    let input = actions.vector("left", "right", "down", "up");
    let wish = basis.0 * input.y + basis.1 * input.x;
    let Some((player, hero)) = world
        .query::<(Entity, &Hero)>()
        .map(|(e, h)| (e, h.clone()))
        .next()
    else {
        return;
    };
    let speed = if actions.pressed("run") {
        hero.run
    } else {
        hero.walk
    };
    let attack = actions.just_pressed("attack") && hero.cooldown <= 0.0;
    if let Some(h) = world.get_mut::<Hero>(player) {
        h.time += dt;
        h.cooldown = (h.cooldown - dt).max(0.0);
        h.invulnerable = (h.invulnerable - dt).max(0.0);
        if attack {
            h.cooldown = 0.5;
        }
    }
    let Some(c) = world.get_mut::<CharacterController3d>(player) else {
        return;
    };
    c.velocity.x = wish.x * speed;
    c.velocity.z = wish.z * speed;
    if actions.just_pressed("jump") {
        c.request_jump(6.0);
    }
    let flat = Vec3::new(c.velocity.x, 0.0, c.velocity.z);
    if flat.length() > 0.1
        && let Some(t) = world.get_mut::<Transform>(player)
    {
        let face = Quat::from_rotation_y(f32::atan2(flat.x, flat.z));
        t.rotation = t.rotation.slerp(face, 0.25);
    }
    let model = world
        .children(player)
        .iter()
        .copied()
        .find(|e| world.get::<Animator3d>(*e).is_some());
    if let Some(animator) = model.and_then(|m| world.get_mut::<Animator3d>(m)) {
        animator.set("speed", flat.length());
        if attack {
            animator.trigger("attack");
        }
    }
    if attack {
        swing(world, player);
    }
}

/// 칼질: 앞쪽 `SWORD_RANGE` 안 골렘에 1 피해, 쓰러지면 불꽃과 함께 사라진다.
fn swing(world: &mut World, player: Entity) {
    let Some(at) = world.get::<GlobalTransform>(player).copied() else {
        return;
    };
    let forward = (at.rotation * Vec3::Z).as_dvec3();
    if let Some(audio) = world.resource_mut::<Audio>() {
        audio.play("audio/throw.wav");
    }
    let golems: Vec<(Entity, DVec3)> = world
        .query::<(Entity, &Golem, &GlobalTransform)>()
        .map(|(e, _, g)| (e, g.translation))
        .collect();
    for (golem, pos) in golems {
        let to = DVec3::new(pos.x - at.translation.x, 0.0, pos.z - at.translation.z);
        let d = to.length();
        if d > SWORD_RANGE || (d > 0.5 && to.normalize().dot(forward) < 0.3) {
            continue;
        }
        let Some(g) = world.get_mut::<Golem>(golem) else {
            continue;
        };
        g.hp = g.hp.saturating_sub(1);
        let dead = g.hp == 0;
        info!(hp = g.hp, "골렘 피격");
        world.spawn((Transform::from_translation(pos + DVec3::Y), debris()));
        let push = to.normalize_or_zero().as_vec3() * 5.0;
        if let Some(agent) = world.get_mut::<NavAgent3d>(golem) {
            agent.stun(0.35);
        }
        if let Some(c) = world.get_mut::<CharacterController3d>(golem) {
            c.velocity.x = push.x;
            c.velocity.z = push.z;
        }
        if dead {
            world.despawn_recursive(golem);
            world.spawn((
                Transform::from_translation(pos + DVec3::Y * 0.5)
                    .with_rotation(Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2)),
                Decal3d {
                    image: Some(AssetRef::path("images/scorch.png")),
                    size: Vec3::new(2.6, 2.6, 2.5),
                    ..Decal3d::default()
                },
            ));
            let mut burst = ParticleEmitter3d::once("effects/fire.particle.ron");
            burst.scale = 0.03;
            burst.brightness = 4000.0;
            world.spawn((Transform::from_translation(pos + DVec3::Y), burst));
            if let Some(audio) = world.resource_mut::<Audio>() {
                audio.play("audio/kill.wav");
            }
        } else if let Some(audio) = world.resource_mut::<Audio>() {
            audio.play("audio/impact.wav");
        }
    }
}

/// 공격 상태일 때만 칼 궤적을 남긴다.
fn sword_trail(world: &mut World) {
    let attacking = world.query::<&Animator3d>().any(|a| a.state == "attack");
    for trail in world.query::<&mut Trail3d>() {
        trail.emitting = attacking;
    }
}

/// 칼에 맞은 골렘에서 튀는 돌 파편 (조명 받는 정육면체 메시 입자, 골렘 발밑에서 튐).
fn debris() -> ParticleEmitter3d {
    ParticleEmitter3d {
        mesh: Some(MeshSource::Cube { size: 1.0 }),
        material: Material3d {
            base_color: Color::rgba(0.62, 0.58, 0.54, 1.0),
            roughness: 0.9,
            ..Material3d::default()
        },
        spin: 540.0,
        floor: Some(-1.0),
        ..ParticleEmitter3d::once("effects/debris.particle.ron")
    }
}

/// 골렘: 주인공이 `aggro` 안이면 쫓고(1.5 m 넘게 움직였을 때만 다시 찾음), 아니면 집으로. 가까우면 때린다.
fn golems(world: &mut World) {
    if !playing(world) {
        for agent in world.query::<&mut NavAgent3d>() {
            agent.target = None;
        }
        return;
    }
    let dt = world.resource::<Time>().map_or(0.0, Time::delta_secs);
    let Some((player, target)) = world
        .query::<(Entity, &Hero, &GlobalTransform)>()
        .map(|(e, _, g)| (e, g.translation))
        .next()
    else {
        return;
    };
    let list: Vec<(Entity, Golem, DVec3)> = world
        .query::<(Entity, &Golem, &GlobalTransform)>()
        .map(|(e, g, t)| (e, g.clone(), t.translation))
        .collect();
    let mut hits = 0;
    for (entity, golem, pos) in list {
        let flat = DVec3::new(target.x - pos.x, 0.0, target.z - pos.z).length();
        let home_d = (golem.home.as_dvec3() - pos).length();
        let chase = target.as_vec3();
        let wanted = if flat < f64::from(golem.aggro) && home_d < f64::from(golem.aggro) * 2.0 {
            chase
        } else {
            golem.home
        };
        if let Some(agent) = world.get_mut::<NavAgent3d>(entity)
            && agent.target.is_none_or(|t| t.distance(wanted) > 1.5)
        {
            agent.target = Some(wanted);
        }
        if let Some(g) = world.get_mut::<Golem>(entity) {
            g.cooldown = (g.cooldown - dt).max(0.0);
            if flat < GOLEM_REACH && g.cooldown <= 0.0 {
                g.cooldown = 1.0;
                hits += 1;
            }
        }
    }
    for _ in 0..hits {
        hurt(world, player);
    }
}

/// 주인공 피격. 체력이 다하면 골짜기를 처음부터.
fn hurt(world: &mut World, player: Entity) {
    let Some(h) = world.get_mut::<Hero>(player) else {
        return;
    };
    if h.invulnerable > 0.0 || h.hp == 0 {
        return;
    }
    h.hp -= 1;
    h.invulnerable = 0.8;
    let dead = h.hp == 0;
    warn!(hp = h.hp, "주인공 피격");
    if let Some(audio) = world.resource_mut::<Audio>() {
        audio.play("audio/impact.wav");
    }
    if dead && let Some(flow) = world.resource_mut::<SceneFlow>() {
        flow.change(SceneChange::to(LEVEL_SCENE).fade(0.4));
    }
}

/// 불씨 줍기, 사당 도착.
fn touch(world: &mut World) {
    if !playing(world) {
        return;
    }
    let Some((player, at, embers)) = world
        .query::<(Entity, &Hero, &GlobalTransform)>()
        .map(|(e, h, g)| (e, g.translation, h.embers))
        .next()
    else {
        return;
    };
    let near = |p: DVec3, r: f64| (p - at).length() < r;
    let picked: Vec<(Entity, DVec3)> = world
        .query::<(Entity, &Ember, &GlobalTransform)>()
        .map(|(e, _, g)| (e, g.translation))
        .filter(|(_, p)| near(*p, PICK_RANGE + 0.5))
        .collect();
    for (ember, pos) in picked {
        world.despawn_recursive(ember);
        if let Some(h) = world.get_mut::<Hero>(player) {
            h.embers += 1;
            info!(embers = h.embers, "불씨");
        }
        let mut sparkle = ParticleEmitter3d::once("effects/fire.particle.ron");
        sparkle.scale = 0.02;
        sparkle.brightness = 6000.0;
        world.spawn((Transform::from_translation(pos), sparkle));
        if let Some(audio) = world.resource_mut::<Audio>() {
            audio.play("audio/kill.wav");
        }
    }
    let at_shrine = world
        .query::<(&Shrine, &GlobalTransform)>()
        .any(|(_, g)| near(g.translation, SHRINE_RANGE));
    let embers = world.get::<Hero>(player).map_or(embers, |h| h.embers);
    if at_shrine
        && embers >= EMBERS
        && let Some(state) = world.resource_mut::<GameState>()
    {
        state.set("clear");
    }
}

/// 새로 나온 골렘의 집을 정한다.
fn prepare(world: &mut World) {
    let fresh: Vec<(Entity, Vec3)> = world
        .query::<(Entity, &Golem, &Transform)>()
        .filter(|(_, g, _)| g.home == Vec3::ZERO)
        .map(|(e, _, t)| (e, t.translation.as_vec3()))
        .collect();
    for (e, at) in fresh {
        if let Some(g) = world.get_mut::<Golem>(e) {
            g.home = at;
        }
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

/// shrine 게임 플러그인.
#[derive(Debug, Clone, Copy, Default)]
pub struct ShrinePlugin;

impl Plugin for ShrinePlugin {
    fn build(&self, app: &mut App) {
        app.register_component::<Hero>()
            .register_component::<ShrineProgress>()
            .register_component::<Golem>()
            .register_component::<Ember>()
            .register_component::<Shrine>()
            .register_command::<PauseCommand>()
            .insert_resource(Localization::with_locale("ko"))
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
                    .bind("attack", KeyCode::J)
                    .bind("attack", KeyCode::Enter)
                    .bind("pause", KeyCode::Escape)
                    .bind("up", GamepadAxis::LeftStickY.positive())
                    .bind("down", GamepadAxis::LeftStickY.negative())
                    .bind("left", GamepadAxis::LeftStickX.negative())
                    .bind("right", GamepadAxis::LeftStickX.positive())
                    .bind("jump", GamepadButton::South)
                    .bind("attack", GamepadButton::West)
                    .bind("run", GamepadButton::RightTrigger)
                    .bind("pause", GamepadButton::Start)
                    .deadzone(0.2),
            )
            .add_startup_system(start)
            .add_systems(Stage::Update, flow)
            .add_systems(Stage::Update, apply_settings)
            .add_systems(Stage::Update, pause_key)
            .add_systems(Stage::Update, prepare)
            .add_systems(Stage::Update, control)
            .add_systems(Stage::Update, golems)
            .add_systems(Stage::Update, sword_trail)
            .add_systems(Stage::PostUpdate, touch);
    }
}
