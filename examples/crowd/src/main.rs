//! M12 잡 시스템 시연: 2만 에이전트 크라우드.

use crowd::CrowdPlugin;
use engine::prelude::*;

fn main() -> anyhow::Result<()> {
    let args = AppArgs::from_env()?;
    let agents = args
        .rest
        .iter()
        .position(|a| a == "--agents")
        .and_then(|i| args.rest.get(i + 1))
        .map(|n| n.parse::<u32>())
        .transpose()?
        .unwrap_or(20_000);
    let mut app = App::new();
    app.add_plugins(DefaultPlugins::new(args).title("rustengine — crowd (M12 잡 시스템)"))
        .add_plugins(CrowdPlugin { agents });
    std::process::exit(app.run().code());
}
