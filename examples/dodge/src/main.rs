//! M3/M4 데모 게임 "dodge": 우주선으로 슬라임을 피해 동전을 모은다.
//!
//! ```text
//! cargo run -p dodge                                    # 창 모드 (WASD / 방향키, F1 개발 도구, F2 통계)
//! cargo run -p dodge -- --remote 0                      # + AI가 MCP로 조작
//! cargo run -p dodge -- --headless --offscreen --remote 0   # 창 없이 GPU로 그려 스크린숏
//! ```

use dodge::DodgePlugin;
use engine::prelude::*;

fn main() -> anyhow::Result<()> {
    let args = AppArgs::from_env()?;
    let mut app = App::new();
    app.add_plugins(DefaultPlugins::new(args).title("rustengine — dodge"))
        .add_plugins(DodgePlugin);
    std::process::exit(app.run().code());
}
