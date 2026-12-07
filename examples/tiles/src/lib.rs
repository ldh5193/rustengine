//! 타일맵 예제의 게임 로직: 씬을 읽고, L로 밤(2D 조명)을, K로 블룸을 켜고 끈다.

use engine::prelude::*;
use engine::scene::load_scene_file;

fn load(world: &mut World) {
    let path = world.resource::<AssetServer>().map_or_else(
        || std::path::PathBuf::from("assets/scenes/tiles.scene.ron"),
        |assets| assets.path("scenes/tiles.scene.ron"),
    );
    if let Err(error) = load_scene_file(world, &path) {
        error!(%error, "씬 로드 실패");
        request_exit(world, AppExit::Error(3));
    }
}

/// 밤 모드 환경광.
pub const NIGHT: Color = Color::rgba(0.08, 0.08, 0.16, 1.0);

fn night(world: &mut World) {
    if !world
        .resource::<Keys>()
        .is_some_and(|k| k.just_pressed(KeyCode::L))
    {
        return;
    }
    let Some(camera) = world.query::<(Entity, &Camera2d)>().map(|(e, _)| e).next() else {
        return;
    };
    if world.remove::<Lighting2d>(camera).is_none() {
        world.insert(camera, Lighting2d { ambient: NIGHT });
    }
}

fn bloom(world: &mut World) {
    if !world
        .resource::<Keys>()
        .is_some_and(|k| k.just_pressed(KeyCode::K))
    {
        return;
    }
    let Some(camera) = world.query::<(Entity, &Camera2d)>().map(|(e, _)| e).next() else {
        return;
    };
    if world.remove::<Bloom2d>(camera).is_none() {
        world.insert(camera, Bloom2d::default());
    }
}

/// 타일맵 예제: 시작할 때 `scenes/tiles.scene.ron`을 읽는다. L = 밤 (공·Seeker가 빛나고 기둥 그림자, 돌 돔 노멀맵), K = 블룸.
#[derive(Debug, Clone, Copy, Default)]
pub struct TilesPlugin;

impl Plugin for TilesPlugin {
    fn build(&self, app: &mut App) {
        app.add_startup_system(load)
            .add_systems(Stage::Update, night)
            .add_systems(Stage::Update, bloom);
    }
}
