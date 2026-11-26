//! M6 첫 2D 게임 "swarm": 몰려오는 적을 쏘아 버틴다.
//!
//! ```text
//! cargo run -p swarm                                   # 창 모드 (WASD 이동, 방향키 사격, R 재시작, F1 개발 도구)
//! cargo run -p swarm -- --replay saved/journal/run-….jsonl   # 녹화된 판을 그대로 다시 보기
//! cargo run -p swarm -- --headless --replay … --remote 0     # 헤드리스로 재생 → 끝나면 멈춤, MCP로 조사
//!
//! # 2인 플레이 (M8): 전용 서버 + 클라이언트 둘
//! cargo run -p swarm -- --headless --serve 5000        # 서버 (창 없음, 플레이어 없음)
//! cargo run -p swarm -- --connect 127.0.0.1:5000       # 클라이언트 (창, 각자 WASD·방향키)
//! ```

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
