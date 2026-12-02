//! 타일맵 예제의 게임 로직: 씬을 읽는다.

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

/// 타일맵 예제: 시작할 때 `scenes/tiles.scene.ron`을 읽는다.
#[derive(Debug, Clone, Copy, Default)]
pub struct TilesPlugin;

impl Plugin for TilesPlugin {
    fn build(&self, app: &mut App) {
        app.add_startup_system(load);
    }
}
