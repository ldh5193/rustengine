//! M11 3D 물리 + 오디오 샌드박스.

use engine::prelude::*;
use sandbox3d::Sandbox3dPlugin;

fn main() -> anyhow::Result<()> {
    let args = AppArgs::from_env()?;
    let mut app = App::new();
    app.add_plugins(DefaultPlugins::new(args).title("rustengine — 3D sandbox"))
        .add_plugins(Sandbox3dPlugin);
    std::process::exit(app.run().code());
}
