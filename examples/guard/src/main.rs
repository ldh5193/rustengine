//! M10 경비병: 비헤이비어 트리로 순찰 → 추격 → 조사.

use engine::prelude::*;
use guard::GuardPlugin;

fn main() -> anyhow::Result<()> {
    let args = AppArgs::from_env()?;
    let mut app = App::new();
    app.add_plugins(DefaultPlugins::new(args).title("rustengine — guard (비헤이비어 트리)"))
        .add_plugins(GuardPlugin);
    std::process::exit(app.run().code());
}
