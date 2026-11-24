//! M7 2D 물리 샌드박스: 쌓기·피라미드·공·움직이는 발판.
//!
//! ```text
//! cargo run -p physics_sandbox                         # 창 모드: Space 상자, B 공, F3 콜라이더 표시, R 처음부터
//! cargo run -p physics_sandbox -- --headless --frames 600 --bodies 1000   # 강체 1000개 성능 측정 (cargo xtask budget)
//! ```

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
