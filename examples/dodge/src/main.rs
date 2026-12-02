//! M3/M4 데모 게임 "dodge": 우주선으로 슬라임을 피해 동전을 모은다.

use dodge::DodgePlugin;
use engine::prelude::*;

fn main() -> anyhow::Result<()> {
    let args = AppArgs::from_env()?;
    let mut app = App::new();
    app.add_plugins(DefaultPlugins::new(args).title("rustengine — dodge"))
        .add_plugins(DodgePlugin);
    std::process::exit(app.run().code());
}
