//! M7 2D 물리 샌드박스.

use engine::prelude::*;
use physics_sandbox::SandboxPlugin;

fn main() -> anyhow::Result<()> {
    let args = AppArgs::from_env()?;
    let bodies = args
        .rest
        .iter()
        .position(|a| a == "--bodies")
        .and_then(|i| args.rest.get(i + 1))
        .map(|n| n.parse::<u32>())
        .transpose()?;
    let mut app = App::new();
    app.add_plugins(DefaultPlugins::new(args).title("rustengine — physics sandbox"))
        .add_plugins(SandboxPlugin { bench: bodies });
    std::process::exit(app.run().code());
}
