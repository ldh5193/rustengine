//! `rengine-editor`: 독립 에디터 (M14).
//!
//! ```text
//! cargo run -p engine_editor -- --game dodge --scene scenes/dodge.scene.ron
//! cargo run -p engine_editor -- --game viewer3d --scene scenes/viewer3d.scene.ron
//! cargo run -p engine_editor -- --headless --offscreen --remote 0 --game dodge   # AI가 MCP로 (editor.* 명령)
//! ```
//!
//! 에디터 전용 인자: `--game <패키지>`(스키마·Play), `--scene <경로>`(시작할 때 열 씬),
//! `--schema <경로>`(스키마 파일 직접), `--no-schema-refresh`(게임을 돌려 스키마를 갱신하지 않음),
//! `--schema-refresh`(게임·엔진 소스가 그대로여도 갱신 — 기본은 소스가 스키마보다 새로울 때만).
//! 나머지는 엔진 공통 인자 (`--assets`, `--remote` ...).

use std::path::PathBuf;

use engine::prelude::*;
use engine_editor::project::SchemaRefresh;
use engine_editor::{EditorPlugin, Project};

fn main() -> anyhow::Result<()> {
    let args = AppArgs::from_env()?;
    let mut game = None;
    let mut scene = None;
    let mut schema = None;
    let mut refresh = SchemaRefresh::Auto;
    let mut rest = args.rest.iter();
    while let Some(arg) = rest.next() {
        let mut value = |name: &str| {
            rest.next()
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("{name} 뒤에 값이 필요합니다"))
        };
        match arg.as_str() {
            "--game" => game = Some(value("--game")?),
            "--scene" => scene = Some(PathBuf::from(value("--scene")?)),
            "--schema" => schema = Some(PathBuf::from(value("--schema")?)),
            "--no-schema-refresh" => refresh = SchemaRefresh::Never,
            "--schema-refresh" => refresh = SchemaRefresh::Always,
            other => anyhow::bail!("알 수 없는 인자: {other}"),
        }
    }
    let root = std::env::current_dir()?;
    let assets = if args.assets.is_absolute() {
        args.assets.clone()
    } else {
        root.join(&args.assets)
    };
    let project = Project {
        root,
        assets,
        game,
        schema,
        refresh_schema: refresh,
    };
    let title = match &project.game {
        Some(g) => format!("rustengine 에디터 — {g}"),
        None => "rustengine 에디터".to_owned(),
    };
    let mut app = App::new();
    app.add_plugins(DefaultPlugins::new(args).title(title))
        .add_plugins(EditorPlugin {
            project,
            open: scene,
        });
    let exit = app.run();
    std::process::exit(exit.code());
}
