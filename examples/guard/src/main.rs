//! M10 경비병: 비헤이비어 트리로 순찰 → 추격 → 조사.
//!
//! ```text
//! cargo run -p guard                                 # 창 모드 (WASD 이동, R 처음 위치, F1 개발 도구, F4 그래프 뷰)
//! cargo run -p guard -- --headless --remote 0        # AI가 MCP로 조사 (bt_status, graph_check)
//! ```
//!
//! 트리는 `assets/ai/guard.bt.ron`. 실행 중에 고쳐 저장하면 바로 다시 컴파일된다.

use engine::prelude::*;
use guard::GuardPlugin;

fn main() -> anyhow::Result<()> {
    let args = AppArgs::from_env()?;
    let mut app = App::new();
    app.add_plugins(DefaultPlugins::new(args).title("rustengine — guard (비헤이비어 트리)"))
        .add_plugins(GuardPlugin);
    std::process::exit(app.run().code());
}
