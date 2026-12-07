//! M52 3D 검증 게임 "shrine" (`--title`이면 타이틀부터).

use engine::prelude::*;
use shrine::ShrinePlugin;

fn main() -> anyhow::Result<()> {
    let args = AppArgs::from_env()?;
    let mut app = App::new();
    app.add_plugins(DefaultPlugins::new(args).title("rustengine — shrine"))
        .add_plugins(ShrinePlugin);
    std::process::exit(app.run().code());
}
