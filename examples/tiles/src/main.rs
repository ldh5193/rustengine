//! M20 타일맵 예제: 타일 바닥·벽·발판 위에서 공이 구른다.

use engine::prelude::*;
use tiles::TilesPlugin;

fn main() -> anyhow::Result<()> {
    let args = AppArgs::from_env()?;
    let mut app = App::new();
    app.add_plugins(DefaultPlugins::new(args).title("rustengine — tiles"))
        .add_plugins(TilesPlugin);
    std::process::exit(app.run().code());
}
