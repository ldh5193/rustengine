//! M6 첫 2D 게임 "swarm": 몰려오는 적을 쏘아 버틴다 (`--serve`/`--connect`로 2인).

use engine::prelude::*;
use swarm::{SwarmClientPlugin, SwarmPlugin};

fn main() -> anyhow::Result<()> {
    let args = AppArgs::from_env()?;
    let client = args.connect.is_some();
    let title = if client {
        "rustengine — swarm (클라이언트)"
    } else if args.serve.is_some() {
        "rustengine — swarm (서버)"
    } else {
        "rustengine — swarm"
    };
    let mut app = App::new();
    app.add_plugins(DefaultPlugins::new(args).title(title));
    if client {
        app.add_plugins(SwarmClientPlugin);
    } else {
        app.add_plugins(SwarmPlugin);
    }
    std::process::exit(app.run().code());
}
