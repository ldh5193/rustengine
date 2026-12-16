//! `editor.*` 명령: UI와 같은 [`Action`] 경로로 편집한다.

/// `Action` 하나를 그대로 실행하는 쓰기 명령의 `Command` 구현.
macro_rules! action_command {
    ($type:ty, $name:literal, |$this:ident| $action:expr) => {
        impl engine_command::Command for $type {
            const NAME: &'static str = $name;
            const ACCESS: engine_command::Access = engine_command::Access::Write;

            fn run(
                self,
                ctx: &mut engine_command::CommandContext<'_>,
            ) -> Result<engine_command::Json, engine_command::CommandError> {
                let $this = self;
                $crate::commands::run_action(ctx, $action)
            }
        }
    };
}

mod assets;
mod entity;
mod extras;
mod file;
mod prefab;
mod state;
mod terrain;
mod tiles;
mod tools;

use engine_app::App;
use engine_command::{CommandAppExt, CommandContext, CommandError, Json, codes, json};

pub use self::assets::{EditorPreview, EditorSheetClip};
pub use self::entity::{
    EditorCreate, EditorDelete, EditorDuplicate, EditorPick, EditorPlace, EditorReparent, EditorSet,
};
pub use self::extras::{
    EditorAutosave, EditorGizmo, EditorHelpers, EditorLive, EditorPackage, EditorProblems,
    EditorQuickOpen,
};
pub use self::file::{EditorOpen, EditorPlay, EditorRedo, EditorSave, EditorStop, EditorUndo};
pub use self::prefab::{EditorPrefabApply, EditorPrefabCreate, EditorPrefabUnpack, EditorRevert};
pub use self::state::{EditorLayout, EditorSelect, EditorStateCommand, EditorView};
pub use self::terrain::EditorTerrain;
pub use self::tiles::{EditorTileFill, EditorTilePaint};
pub use self::tools::{
    EditorAssetCreate, EditorAssetDelete, EditorAssetImport, EditorAssetMove, EditorCode,
    EditorComponent, EditorConsole, EditorCopy, EditorLog, EditorOpenExternal, EditorPaste,
    EditorReload, EditorRename, EditorSelectRect, EditorSettings, EditorSnap,
};
use crate::EditorState;
use crate::actions::{Action, apply_now};
use crate::doc::EditorDoc;

/// 명령들을 등록한다.
pub fn register(app: &mut App) {
    app.register_command::<EditorStateCommand>()
        .register_command::<EditorOpen>()
        .register_command::<EditorSelect>()
        .register_command::<EditorSet>()
        .register_command::<EditorCreate>()
        .register_command::<EditorDelete>()
        .register_command::<EditorDuplicate>()
        .register_command::<EditorReparent>()
        .register_command::<EditorPlace>()
        .register_command::<EditorPick>()
        .register_command::<EditorTerrain>()
        .register_command::<EditorUndo>()
        .register_command::<EditorRedo>()
        .register_command::<EditorSave>()
        .register_command::<EditorPlay>()
        .register_command::<EditorStop>()
        .register_command::<EditorView>()
        .register_command::<EditorPrefabCreate>()
        .register_command::<EditorPrefabUnpack>()
        .register_command::<EditorRevert>()
        .register_command::<EditorPrefabApply>()
        .register_command::<EditorLayout>()
        .register_command::<EditorTilePaint>()
        .register_command::<EditorTileFill>()
        .register_command::<EditorPreview>()
        .register_command::<EditorSheetClip>()
        .register_command::<EditorRename>()
        .register_command::<EditorCopy>()
        .register_command::<EditorPaste>()
        .register_command::<EditorSelectRect>()
        .register_command::<EditorSnap>()
        .register_command::<EditorSettings>()
        .register_command::<EditorComponent>()
        .register_command::<EditorAssetCreate>()
        .register_command::<EditorAssetMove>()
        .register_command::<EditorAssetDelete>()
        .register_command::<EditorAssetImport>()
        .register_command::<EditorCode>()
        .register_command::<EditorConsole>()
        .register_command::<EditorReload>()
        .register_command::<EditorLog>()
        .register_command::<EditorOpenExternal>()
        .register_command::<EditorHelpers>()
        .register_command::<EditorGizmo>()
        .register_command::<EditorAutosave>()
        .register_command::<EditorProblems>()
        .register_command::<EditorLive>()
        .register_command::<EditorPackage>()
        .register_command::<EditorQuickOpen>();
}

/// 에디터 리소스가 없을 때의 오류.
fn missing(what: &str) -> CommandError {
    CommandError::new(
        codes::UNSUPPORTED,
        format!("{what}가 없습니다 (EditorPlugin?)"),
    )
}

/// 동작을 바로 처리하고 에디터 상태와 새 로그(`messages`)를 돌려준다.
fn run_action(ctx: &mut CommandContext<'_>, action: Action) -> Result<Json, CommandError> {
    if ctx.world.resource::<EditorDoc>().is_none() {
        return Err(missing("EditorDoc"));
    }
    let before = ctx
        .world
        .resource::<EditorState>()
        .map_or(0, |s| s.log.len());
    apply_now(ctx.world, action);
    let mut out = state::state_json(ctx.world);
    let new_log: Vec<String> = ctx
        .world
        .resource::<EditorState>()
        .map_or_default(|s| s.log.iter().skip(before).cloned().collect());
    out["messages"] = json!(new_log);
    Ok(out)
}

/// 엔티티를 고른 뒤 동작을 처리한다 (없는 키면 오류).
fn select_then(
    ctx: &mut CommandContext<'_>,
    key: String,
    action: Action,
) -> Result<Json, CommandError> {
    if ctx
        .world
        .resource::<EditorDoc>()
        .is_some_and(|d| d.entity(&key).is_none())
    {
        return Err(CommandError::new(
            codes::ENTITY_NOT_FOUND,
            format!("엔티티 `{key}`가 없습니다"),
        ));
    }
    apply_now(ctx.world, Action::Select(Some(key)));
    run_action(ctx, action)
}
