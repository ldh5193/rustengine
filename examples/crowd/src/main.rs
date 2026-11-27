//! M12 잡 시스템 시연: 2만 에이전트 크라우드.
//!
//! ```text
//! cargo run -p crowd --release                        # 창 모드: T = 1 스레드 ↔ 코어 수, F2 통계
//! cargo run -p crowd --release -- --headless --frames 600 --threads 1   # 순차 기준
//! cargo run -p crowd -- --agents 5000                 # 에이전트 수
//! ```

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
