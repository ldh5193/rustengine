//! 타일맵: 글자 격자 층을 32×32 청크 단위로 그리고, 충돌 층을 합친 정적 콜라이더로 만든다.

mod chunks;
mod colliders;
mod commands;
mod grid;
mod map;
#[cfg(feature = "script")]
mod script;

use engine_app::{App, Plugin, Stage};
use engine_command::CommandAppExt;
use engine_scene::SceneAppExt;

pub use chunks::TilemapCache;
pub use commands::{TilemapFill, TilemapGet, TilemapPick, TilemapSet};
pub use grid::{CHUNK, EMPTY, Grid, is_blank};
pub use map::{TileCollider, TileLayer, TileLegend, TileShape, Tilemap, TilemapError};

/// 타일맵 기능: `Tilemap` 등록, 청크 그리기 묶음·충돌, `tilemap.*` 명령.
#[derive(Debug, Clone, Copy, Default)]
pub struct TilemapPlugin;

impl Plugin for TilemapPlugin {
    fn build(&self, app: &mut App) {
        app.register_component::<Tilemap>()
            .register_command::<TilemapSet>()
            .register_command::<TilemapFill>()
            .register_command::<TilemapGet>()
            .register_command::<TilemapPick>()
            .add_systems(Stage::PostUpdate, chunks::update_tilemaps);
        #[cfg(feature = "script")]
        script::install(app);
    }
}

#[cfg(test)]
mod tests;
