//! M11 3D 물리 + 오디오 샌드박스.
//!
//! ```text
//! cargo run -p sandbox3d                                     # 창: Space 공 던지기, F3 콜라이더, R 처음부터, 끌기·휠 카메라
//! cargo run -p sandbox3d -- --headless --offscreen --remote 0  # AI 조사: physics3d_*, audio_capture, render_screenshot
//! ```

use engine::prelude::*;
use sandbox3d::Sandbox3dPlugin;

fn main() -> anyhow::Result<()> {
    let args = AppArgs::from_env()?;
    let mut app = App::new();
    app.add_plugins(DefaultPlugins::new(args).title("rustengine — 3D sandbox"))
        .add_plugins(Sandbox3dPlugin);
    std::process::exit(app.run().code());
}
