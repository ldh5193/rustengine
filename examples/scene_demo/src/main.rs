//! M1 예제: 텍스트 씬을 로드 → 시뮬레이션 → 저장.
//!
//! ```text
//! cargo run -p scene_demo -- --headless --frames 120 --export-schema .engine/schema.json
//! cargo run -p scene_demo -- --headless --remote 0      (원격 제어: 실시간 속도, engine.exit로 종료)
//!   --scene <경로>   읽을 씬 (기본 assets/scenes/demo.scene.ron)
//!   --save <경로>    마지막 프레임에 저장할 곳 (기본 saved/scenes/demo.scene.ron)
//! ```

use std::path::PathBuf;

use engine::app::ExitRequest;
use engine::prelude::*;
use engine::scene::{load_scene_file, save_scene_file};

/// 체력. 0이 되면 쓰러진다.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
struct Health {
    /// 현재 체력
    current: f32,
    /// 최대 체력
    max: f32,
}

impl Default for Health {
    fn default() -> Self {
        Self {
            current: 100.0,
            max: 100.0,
        }
    }
}

/// 소속 팀.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
enum Team {
    /// 중립
    #[default]
    Neutral,
    /// 플레이어 편
    Player,
    /// 적
    Enemy,
}

/// 중독: 초당 피해를 입는다.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
struct Poison {
    /// 초당 피해량
    damage_per_sec: f32,
}

/// 소지품.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
struct Inventory {
    /// 아이템 이름 목록
    items: Vec<String>,
    /// 금화
    gold: u32,
}

struct DemoPaths {
    scene: PathBuf,
    save: PathBuf,
}

fn parse_paths(rest: &[String]) -> anyhow::Result<DemoPaths> {
    let mut paths = DemoPaths {
        scene: PathBuf::from("assets/scenes/demo.scene.ron"),
        save: PathBuf::from("saved/scenes/demo.scene.ron"),
    };
    let mut iter = rest.iter();
    while let Some(arg) = iter.next() {
        let value = || anyhow::anyhow!("{arg} 뒤에 경로가 필요합니다");
        match arg.as_str() {
            "--scene" => paths.scene = PathBuf::from(iter.next().ok_or_else(value)?),
            "--save" => paths.save = PathBuf::from(iter.next().ok_or_else(value)?),
            other => anyhow::bail!("알 수 없는 인자: {other}"),
        }
    }
    Ok(paths)
}

fn report(world: &mut World, when: &str) {
    for (name, health, team) in world.query::<(&Name, &Health, &Team)>() {
        info!(
            name = name.as_str(),
            hp = health.current,
            max = health.max,
            team = ?team,
            "{when}"
        );
    }
}

fn load(world: &mut World) {
    let Some(path) = world.resource::<DemoPaths>().map(|p| p.scene.clone()) else {
        return;
    };
    match load_scene_file(world, &path) {
        Ok(loaded) => {
            info!(path = %path.display(), entities = loaded.entities.len(), "씬 로드");
            report(world, "로드 직후");
        }
        Err(error) => {
            error!(%error, "씬 로드 실패");
            request_exit(world, AppExit::Error(3));
        }
    }
}

/// 고정 틱마다 중독 피해. 체력이 0 이하가 되면 삭제 예약.
fn poison(world: &mut World) {
    let dt = world.resource::<Time>().map_or(0.0, Time::fixed_delta_secs);
    let mut commands = Commands::default();
    for (entity, health, poison, name) in world.query::<(Entity, &mut Health, &Poison, &Name)>() {
        health.current = (health.current - poison.damage_per_sec * dt).max(0.0);
        if health.current <= 0.0 {
            info!(name = name.as_str(), "쓰러졌습니다");
            commands.despawn(entity);
        }
    }
    commands.apply(world);
}

/// 마지막 프레임(`--frames`)이나 종료 요청(`engine.exit` 명령 등)이 있는 프레임에 씬을 저장한다.
fn save_on_last_frame(world: &mut World) {
    let frame = world.resource::<Time>().map_or(0, Time::frame);
    let last = world.resource::<AppArgs>().and_then(|a| a.frames);
    let exiting = world.contains_resource::<ExitRequest>();
    if Some(frame) != last && !exiting {
        return;
    }
    report(world, "종료 직전");
    let Some(path) = world.resource::<DemoPaths>().map(|p| p.save.clone()) else {
        return;
    };
    match save_scene_file(world, &path) {
        Ok(()) => info!(path = %path.display(), "씬 저장"),
        Err(error) => error!(%error, "씬 저장 실패"),
    }
}

fn main() -> anyhow::Result<()> {
    let args = AppArgs::from_env()?;
    let paths = parse_paths(&args.rest)?;
    let mut app = App::new();
    app.add_plugins(DefaultPlugins::new(args))
        .register_component::<Health>()
        .register_component::<Team>()
        .register_component::<Poison>()
        .register_component::<Inventory>()
        .insert_resource(paths)
        .add_startup_system(load)
        .add_systems(Stage::FixedUpdate, poison)
        .add_systems(Stage::Last, save_on_last_frame);
    std::process::exit(app.run().code());
}
