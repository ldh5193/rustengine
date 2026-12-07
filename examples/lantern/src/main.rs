//! M44 2D 검증 게임 "lantern" (`--title`이면 타이틀부터).

use engine::prelude::*;
use lantern::LanternPlugin;

fn main() -> anyhow::Result<()> {
    let args = AppArgs::from_env()?;
    let mut app = App::new();
    app.add_plugins(DefaultPlugins::new(args).title("rustengine — lantern"))
        .add_plugins(LanternPlugin);
    std::process::exit(app.run().code());
}
