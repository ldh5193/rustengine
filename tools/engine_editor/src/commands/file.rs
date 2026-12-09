//! 파일·실행 명령: 열기, 저장, Undo·Redo, Play·Stop.

use engine_command::{Access, Command, CommandContext, CommandError, Json};
use engine_reflect::Reflect;

use super::run_action;
use crate::actions::Action;

/// 씬 파일을 연다 (에셋 폴더 기준 경로 또는 실제 경로).
#[derive(Reflect, Default)]
pub struct EditorOpen {
    /// 예: scenes/dodge.scene.ron
    path: String,
}

impl Command for EditorOpen {
    const NAME: &'static str = "editor.open";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        run_action(ctx, Action::Open(self.path.into()))
    }
}

/// 마지막 편집을 되돌린다.
#[derive(Reflect, Default)]
pub struct EditorUndo {}

action_command!(EditorUndo, "editor.undo", |_this| Action::Undo);

/// 되돌린 편집을 다시 한다.
#[derive(Reflect, Default)]
pub struct EditorRedo {}

action_command!(EditorRedo, "editor.redo", |_this| Action::Redo);

/// 문서를 저장한다 (경로를 주면 다른 이름으로).
#[derive(Reflect, Default)]
pub struct EditorSave {
    /// 저장 경로 (에셋 폴더 기준 또는 실제 경로)
    path: Option<String>,
}

action_command!(EditorSave, "editor.save", |this| Action::Save(
    this.path.map(Into::into)
));

/// 편집 중인 문서로 게임을 실행한다 (빌드 포함, 백그라운드). `editor.state`의 `play`가 Running이 되면 실행 중.
#[derive(Reflect, Default)]
pub struct EditorPlay {}

action_command!(EditorPlay, "editor.play", |_this| Action::Play);

/// 실행 중인 게임을 끝낸다 (문서는 Play 전 그대로).
#[derive(Reflect, Default)]
pub struct EditorStop {}

action_command!(EditorStop, "editor.stop", |_this| Action::Stop);
