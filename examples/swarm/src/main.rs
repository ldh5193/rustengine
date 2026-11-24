//! M6 첫 2D 게임 "swarm": 몰려오는 적을 쏘아 버틴다.
//!
//! ```text
//! cargo run -p swarm                                   # 창 모드 (WASD 이동, 방향키 사격, R 재시작, F1 개발 도구)
//! cargo run -p swarm -- --replay saved/journal/run-….jsonl   # 녹화된 판을 그대로 다시 보기
//! cargo run -p swarm -- --headless --replay … --remote 0     # 헤드리스로 재생 → 끝나면 멈춤, MCP로 조사
//! ```

use engine::prelude::*;
use swarm::SwarmPlugin;

fn main() -> anyhow::Result<()> {
    let args = AppArgs::from_env()?;
    let mut app = App::new();
    app.add_plugins(DefaultPlugins::new(args).title("rustengine — swarm"))
        .add_plugins(SwarmPlugin);
    std::process::exit(app.run().code());
}
