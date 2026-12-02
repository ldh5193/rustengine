//! M9 3D 뷰어.

use engine::prelude::*;
use viewer3d::ViewerPlugin;

fn main() -> anyhow::Result<()> {
    let args = AppArgs::from_env()?;
    let mut app = App::new();
    app.add_plugins(DefaultPlugins::new(args).title("rustengine — 3D viewer"))
        .add_plugins(ViewerPlugin);
    std::process::exit(app.run().code());
}
