//! M9 3D 뷰어.
//!
//! ```text
//! cargo run -p viewer3d                                  # 창 (왼쪽 버튼 끌기 = 회전, 휠 = 거리, R = 처음 위치)
//! cargo run -p viewer3d -- --headless --offscreen --remote 0   # AI 조사: render_screenshot, render_graph
//! cargo run -p viewer3d -- --headless --frames 1 --write-scene # 코드 장면을 RON으로 다시 저장
//! ```

use engine::prelude::*;
use viewer3d::ViewerPlugin;

fn main() -> anyhow::Result<()> {
    let args = AppArgs::from_env()?;
    let mut app = App::new();
    app.add_plugins(DefaultPlugins::new(args).title("rustengine — 3D viewer"))
        .add_plugins(ViewerPlugin);
    std::process::exit(app.run().code());
}
