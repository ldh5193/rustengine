//! 도구 명령: 키 바꾸기, 복사·붙여넣기, 사각형 선택, 스냅·설정, 에셋 파일, 코드 편집기, 명령 입력줄.

use engine_command::{Access, Command, CommandContext, CommandError, Json, codes, json};
use engine_reflect::Reflect;

use super::{run_action, select_then};
use crate::actions::{Action, apply_now};
use crate::code::CodeEditor;
use crate::{AssetKind, EditorState};

/// 엔티티 키를 바꾼다 (자식·프리팹 연결·선택이 따라간다).
#[derive(Reflect, Default)]
pub struct EditorRename {
    /// 지금 키
    key: String,
    /// 새 키
    to: String,
}

action_command!(EditorRename, "editor.rename", |this| Action::Rename {
    key: this.key,
    to: this.to
});

/// 엔티티들을 자손과 함께 에디터 클립보드에 담는다 (`keys`가 비면 지금 선택, `cut`이면 담고 지운다).
#[derive(Reflect, Default)]
pub struct EditorCopy {
    /// 복사할 엔티티 키들
    keys: Option<Vec<String>>,
    /// 잘라내기
    cut: Option<bool>,
}

impl Command for EditorCopy {
    const NAME: &'static str = "editor.copy";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        if let Some(keys) = self.keys.filter(|k| !k.is_empty()) {
            apply_now(ctx.world, Action::SelectMany(keys));
        }
        let action = if self.cut == Some(true) {
            Action::Cut
        } else {
            Action::Copy
        };
        run_action(ctx, action)
    }
}

/// 클립보드의 엔티티들을 겹치지 않는 새 키로 넣고 고른다.
#[derive(Reflect, Default)]
pub struct EditorPaste {}

action_command!(EditorPaste, "editor.paste", |_this| Action::Paste);

/// 뷰포트의 화면 사각형(포인트) 안에 위치가 보이는 엔티티를 고른다.
#[derive(Reflect, Default)]
pub struct EditorSelectRect {
    /// 사각형의 두 모서리 [x0, y0, x1, y1]
    rect: [f32; 4],
    /// 지금 선택에 더한다
    add: Option<bool>,
}

action_command!(EditorSelectRect, "editor.select_rect", |this| {
    Action::SelectRect {
        rect: this.rect,
        add: this.add == Some(true),
    }
});

/// 기즈모 스냅과 격자 표시를 바꾼다 (준 것만, 설정 파일에 저장).
#[derive(Reflect, Default)]
pub struct EditorSnap {
    /// 늘 스냅 (끄면 Ctrl을 누를 때만)
    always: Option<bool>,
    /// 격자 보기
    grid: Option<bool>,
    /// 2D 이동 간격 (px)
    move_2d: Option<f64>,
    /// 3D 이동 간격 (m)
    move_3d: Option<f64>,
    /// 회전 간격 (도)
    angle: Option<f64>,
    /// 크기 간격
    scale: Option<f32>,
}

impl Command for EditorSnap {
    const NAME: &'static str = "editor.snap";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let mut snap = ctx
            .world
            .resource::<EditorState>()
            .map_or_default(|s| s.snap);
        snap.always = self.always.unwrap_or(snap.always);
        snap.grid = self.grid.unwrap_or(snap.grid);
        snap.move_2d = self.move_2d.unwrap_or(snap.move_2d);
        snap.move_3d = self.move_3d.unwrap_or(snap.move_3d);
        snap.angle = self.angle.unwrap_or(snap.angle);
        snap.scale = self.scale.unwrap_or(snap.scale);
        run_action(ctx, Action::SetSnap(snap))
    }
}

/// 환경 설정을 바꾼다 (준 것만, 설정 파일에 저장).
#[derive(Reflect, Default)]
pub struct EditorSettings {
    /// 외부 편집기 명령 (`{file}`·`{line}` 자리 표시, 예: `code -g {file}:{line}`)
    external_editor: Option<String>,
    /// UI 배율 (0.5~3)
    ui_scale: Option<f32>,
    /// 자동 저장 간격 (초, 0 = 끔)
    autosave_secs: Option<f32>,
}

impl Command for EditorSettings {
    const NAME: &'static str = "editor.settings";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let mut settings = ctx
            .world
            .resource::<EditorState>()
            .map_or_default(|s| s.settings.clone());
        if let Some(command) = self.external_editor {
            settings.external_editor = command;
        }
        if let Some(scale) = self.ui_scale {
            settings.ui_scale = scale.clamp(0.5, 3.0);
        }
        if let Some(secs) = self.autosave_secs {
            settings.autosave_secs = secs.clamp(0.0, 3600.0);
        }
        run_action(ctx, Action::SetSettings(settings))
    }
}

/// 컴포넌트를 복사(`copy`)·붙여넣기(`paste`)·기본값으로(`reset`) 한다.
#[derive(Reflect, Default)]
pub struct EditorComponent {
    /// 엔티티 키
    key: String,
    /// 컴포넌트 이름 (`paste`에서는 쓰지 않는다)
    name: Option<String>,
    /// `copy`·`paste`·`reset`
    op: String,
}

impl Command for EditorComponent {
    const NAME: &'static str = "editor.component";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let name = self.name.unwrap_or_default();
        let key = self.key.clone();
        let action = match self.op.as_str() {
            "copy" => Action::CopyComponent { key, name },
            "paste" => Action::PasteComponent { key },
            "reset" => Action::ResetComponent { key, name },
            other => {
                return Err(CommandError::new(
                    codes::INVALID_VALUE,
                    format!("모르는 op `{other}`"),
                )
                .hint("copy·paste·reset 가운데 하나"));
            }
        };
        select_then(ctx, self.key, action)
    }
}

/// 새 에셋 파일을 만든다 (`scene` = 빈 씬, `script` = Luau 스크립트 틀).
#[derive(Reflect, Default)]
pub struct EditorAssetCreate {
    /// `scene`·`script`
    kind: String,
    /// 에셋 폴더 기준 경로 (확장자는 알아서 붙는다)
    path: String,
}

impl Command for EditorAssetCreate {
    const NAME: &'static str = "editor.asset_create";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let kind = AssetKind::parse(&self.kind).ok_or_else(|| {
            CommandError::new(codes::INVALID_VALUE, format!("모르는 kind `{}`", self.kind))
                .hint("scene·script 가운데 하나")
        })?;
        run_action(ctx, Action::CreateAsset(kind, self.path))
    }
}

/// 에셋과 `.meta`를 옮기고(이름 바꾸기 포함) 씬·프리팹의 참조 경로를 고친다. 열린 씬은 먼저 저장해야 한다.
#[derive(Reflect, Default)]
pub struct EditorAssetMove {
    /// 지금 경로 (에셋 폴더 기준)
    from: String,
    /// 새 경로
    to: String,
}

action_command!(EditorAssetMove, "editor.asset_move", |this| {
    Action::MoveAsset {
        from: this.from,
        to: this.to,
    }
});

/// 에셋과 `.meta`를 지운다 (결과의 `references` = 지우기 전에 그것을 가리키던 참조 수).
#[derive(Reflect, Default)]
pub struct EditorAssetDelete {
    /// 에셋 폴더 기준 경로
    path: String,
}

impl Command for EditorAssetDelete {
    const NAME: &'static str = "editor.asset_delete";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let references = ctx.world.resource::<crate::Project>().map_or(0, |p| {
            engine_project::assets::count_refs(&p.assets, &self.path)
        });
        let mut out = run_action(ctx, Action::DeleteAsset(self.path))?;
        out["references"] = json!(references);
        Ok(out)
    }
}

/// 바깥 파일들을 에셋 폴더로 복사해 들여온다 (`.meta`가 생긴다).
#[derive(Reflect, Default)]
pub struct EditorAssetImport {
    /// 복사할 파일의 실제 경로들
    files: Vec<String>,
    /// 넣을 폴더 (에셋 폴더 기준, 기본 맨 위)
    folder: Option<String>,
}

action_command!(EditorAssetImport, "editor.asset_import", |this| {
    Action::ImportFiles {
        files: this.files.into_iter().map(Into::into).collect(),
        folder: this.folder.unwrap_or_default(),
    }
});

/// 코드 편집기의 상태 (열린 파일, 바뀜, 문법 오류).
pub(super) fn code_json(world: &engine_ecs::World) -> Json {
    let Some(code) = world.resource::<CodeEditor>() else {
        return Json::Null;
    };
    let files: Vec<Json> = code
        .files
        .iter()
        .map(|f| {
            json!({
                "path": f.shown,
                "dirty": f.dirty(),
                "lines": f.text.lines().count(),
                "error": f.error.as_ref().map(|(line, message)| json!({"line": line, "message": message})),
            })
        })
        .collect();
    json!({
        "visible": code.visible,
        "active": code.files.get(code.active).map(|f| f.shown.clone()),
        "files": files,
    })
}

/// 코드 편집기를 다룬다: `open`(열기, `line`으로 이동)·`set`(`text`로 내용 바꾸기)·`save`(저장, Luau는 문법 검사·실행 중 게임은 바로 다시 읽음)·`close`·`get`(내용 읽기). 결과의 `code`가 편집기 상태.
#[derive(Reflect, Default)]
pub struct EditorCode {
    /// `open`·`set`·`save`·`close`·`get`
    op: String,
    /// 파일 경로 (에셋 폴더 기준, 프로젝트 폴더 기준, 또는 실제 경로). `save`에서 비면 보고 있는 파일
    path: Option<String>,
    /// `set`의 새 내용
    text: Option<String>,
    /// `open`에서 갈 줄 (1부터)
    line: Option<u32>,
}

impl Command for EditorCode {
    const NAME: &'static str = "editor.code";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let need = |path: Option<String>| {
            path.map(std::path::PathBuf::from).ok_or_else(|| {
                CommandError::new(codes::INVALID_VALUE, "path가 필요합니다".to_owned())
            })
        };
        let action = match self.op.as_str() {
            "open" | "get" => Action::OpenCode(need(self.path)?, self.line.map(|l| l as usize)),
            "set" => Action::SetCode(need(self.path)?, self.text.unwrap_or_default()),
            "save" => Action::SaveCode(self.path.map(Into::into)),
            "close" => Action::CloseCode(need(self.path)?),
            other => {
                return Err(CommandError::new(
                    codes::INVALID_VALUE,
                    format!("모르는 op `{other}`"),
                )
                .hint("open·set·save·close·get 가운데 하나"));
            }
        };
        let mut out = run_action(ctx, action)?;
        out["code"] = code_json(ctx.world);
        if self.op == "get" {
            out["text"] = json!(
                ctx.world
                    .resource::<CodeEditor>()
                    .and_then(|c| c.files.get(c.active))
                    .map(|f| f.text.clone())
            );
        }
        Ok(out)
    }
}

/// 명령 입력줄에 한 줄을 넣는다 (`이름 {JSON 인자}`): `editor.*`와 게임이 돌지 않을 때는 에디터에서, Play 중에는 게임에서 실행하고 결과는 `messages`에.
#[derive(Reflect, Default)]
pub struct EditorConsole {
    /// 예: `world.query {"with": ["Player"]}`
    line: String,
}

action_command!(EditorConsole, "editor.console", |this| Action::Console(
    this.line
));

/// Play 중인 게임을 다시 빌드하고 월드를 유지한 채 새 코드로 재시작한다 (백그라운드, `editor.state`의 `reloading`이 false가 되면 끝).
#[derive(Reflect, Default)]
pub struct EditorReload {}

action_command!(EditorReload, "editor.reload", |_this| Action::Reload);

/// 에디터 로그를 읽는다 (`filter`가 든 줄만, `clear`면 읽은 뒤 비운다).
#[derive(Reflect, Default)]
pub struct EditorLog {
    /// 이 글이 든 줄만
    filter: Option<String>,
    /// 읽은 뒤 비운다
    clear: Option<bool>,
}

impl Command for EditorLog {
    const NAME: &'static str = "editor.log";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let filter = self.filter.unwrap_or_default();
        let lines: Vec<String> = ctx.world.resource::<EditorState>().map_or_default(|s| {
            s.log
                .iter()
                .filter(|l| l.contains(&filter))
                .cloned()
                .collect()
        });
        if self.clear == Some(true) {
            apply_now(ctx.world, Action::ClearLog);
        }
        Ok(json!({ "lines": lines }))
    }
}

/// 외부 편집기(설정의 명령, 기본 VS Code)로 파일이나 프로젝트 폴더를 연다.
#[derive(Reflect, Default)]
pub struct EditorOpenExternal {
    /// 열 파일 (비면 프로젝트 폴더)
    path: Option<String>,
    /// 갈 줄 (1부터)
    line: Option<u32>,
}

action_command!(EditorOpenExternal, "editor.open_external", |this| {
    Action::OpenExternal(
        this.path.map(Into::into),
        this.line.map_or(1, |l| l as usize),
    )
});
