//! `window.mode` 명령: 창 모드(전체 화면)를 보고 바꾼다.

use engine_command::{Access, Command, CommandContext, CommandError, Json, codes, json};
use engine_reflect::Reflect;
use engine_window::{WindowMode, WindowSize};

/// 창 모드를 보거나 바꾼다. 전체 화면은 테두리 없는 창을 모니터에 맞추는 방식 (Alt+Enter와 같음)
#[derive(Reflect, Default)]
pub struct WindowModeCommand {
    /// 전체 화면으로 할지 (없으면 그대로 두고 지금 값만 본다)
    fullscreen: Option<bool>,
}

impl Command for WindowModeCommand {
    const NAME: &'static str = "window.mode";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let size = ctx.world.resource::<WindowSize>().copied();
        let Some(mode) = ctx.world.resource_mut::<WindowMode>() else {
            return Err(CommandError::new(codes::UNSUPPORTED, "창이 없습니다")
                .hint("창 모드로 실행하세요 (--headless 없이)"));
        };
        let before = mode.fullscreen;
        if let Some(fullscreen) = self.fullscreen {
            mode.fullscreen = fullscreen;
        }
        Ok(json!({
            "before": before,
            "fullscreen": mode.fullscreen,
            "size": size.map(|s| [s.width, s.height]),
            "applies": "다음 프레임",
        }))
    }
}
