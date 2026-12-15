//! `rengine-editor`: 독립 에디터.
//! 에디터 전용 인자: `--game`(없으면 지금 폴더 프로젝트의 게임), `--scene`, `--schema`, `--schema-refresh`, `--no-schema-refresh`. 나머지는 엔진 공통 인자.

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
    let cargo = engine_project::CargoProject::discover(&root).ok();
    let game = game.or_else(|| {
        let found = cargo.as_ref()?.game(None).ok()?;
        Some(found.name.clone())
    });
    let project = Project {
        root,
        assets,
        cargo,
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
