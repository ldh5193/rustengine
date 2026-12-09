//! 카메라 조작: 입력으로 돌리고 물리로 벽을 피하는 3인칭 카메라.

mod commands;
mod follow;

use engine_app::{App, Plugin, Stage};
use engine_command::CommandAppExt;
use engine_scene::SceneAppExt;

pub use commands::Camera3dStatus;
pub use follow::{CameraFollow3d, CameraFollow3dCache};

/// 3인칭 카메라 기능: `CameraFollow3d` 등록·갱신, `camera3d.status` 명령.
#[derive(Debug, Clone, Copy, Default)]
pub struct CameraPlugin;

impl Plugin for CameraPlugin {
    fn build(&self, app: &mut App) {
        app.register_component::<CameraFollow3d>()
            .add_systems(Stage::Update, follow::follow_cameras)
            .register_command::<Camera3dStatus>();
    }
}
