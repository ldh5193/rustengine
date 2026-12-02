//! 창·GPU 없는 빌드 예제 (데디케이티드 서버 모양).

use engine::prelude::*;

fn simulate(world: &mut World) {
    let Some(time) = world.resource::<Time>() else {
        return;
    };
    if time.fixed_tick() % 60 == 0 {
        info!(tick = time.fixed_tick(), "서버 틱");
    }
}

fn main() -> anyhow::Result<()> {
    let args = AppArgs::from_env()?;
    let mut app = App::new();
    app.add_plugins(DefaultPlugins::new(args))
        .add_systems(Stage::FixedUpdate, simulate);
    std::process::exit(app.run().code());
}
