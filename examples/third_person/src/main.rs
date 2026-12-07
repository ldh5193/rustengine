//! M46 3D 캐릭터 예제 `third_person`: WASD·스틱 이동, Space 점프, Shift 달리기, 오른쪽 끌기·오른쪽 스틱 카메라.

use engine::prelude::*;
use third_person::ThirdPersonPlugin;

fn main() -> anyhow::Result<()> {
    let args = AppArgs::from_env()?;
    let mut app = App::new();
    app.add_plugins(DefaultPlugins::new(args).title("rustengine — third person"))
        .add_plugins(ThirdPersonPlugin);
    std::process::exit(app.run().code());
}
