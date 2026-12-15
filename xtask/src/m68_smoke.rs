//! M68 스모크: 엔진 저장소 밖 프로젝트를 `rengine new`로 만들어 테스트·검사·묶기·에디터 Play까지 돌린다.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::json;

use crate::mcp_smoke::exe;
use crate::path_str;
use crate::smoke_util::{Remote, quiet, spawn_remote, wait_state};

const NAME: &str = "extgame";

/// 프로젝트 폴더에서 도구를 돌리고 성공인지 확인한다. 빌드 결과는 엔진 저장소의 `target`을 함께 쓴다.
pub(crate) fn run_in(project: &Path, root: &Path, program: &Path, args: &[&str]) -> Result<()> {
    let status = Command::new(program)
        .args(args)
        .current_dir(project)
        .env("CARGO_TARGET_DIR", root.join("target"))
        .status()
        .with_context(|| format!("{} 실행 실패", program.display()))?;
    if !status.success() {
        bail!("{} {} 실패 ({status})", program.display(), args.join(" "));
    }
    Ok(())
}

/// 엔진 크레이트는 엔진 저장소에서 빌드한 것과 같은 설정(최적화 없음)으로 두어 다시 빌드하는 양을 줄인다.
fn share_engine_builds(project: &Path, root: &Path) -> Result<()> {
    let manifest = project.join("Cargo.toml");
    let mut text = std::fs::read_to_string(&manifest)?;
    let mut crates: Vec<String> = std::fs::read_dir(root.join("crates"))?
        .filter_map(Result::ok)
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    crates.sort();
    let overrides: Vec<String> = crates
        .iter()
        .map(|name| format!("\n[profile.dev.package.{name}]\nopt-level = 0\n"))
        .collect();
    text.push_str(&overrides.concat());
    std::fs::write(&manifest, text)?;
    Ok(())
}

fn editor_play(project: &Path, root: &Path, out: &Path) -> Result<()> {
    let mut editor = Command::new(exe(root, "rengine-editor"));
    quiet(&mut editor, project);
    editor
        .env("CARGO_TARGET_DIR", root.join("target"))
        .args(["--headless", "--offscreen", "--size", "1280x720"])
        .args(["--scene", "scenes/main.scene.ron"]);
    let remote = Remote {
        info: "editor.json",
        ..Remote::new("xtask-m68")
    };
    let (_process, mut mcp) = spawn_remote(&mut editor, root, out, &remote)?;
    let logged = |s: &serde_json::Value, prefix: &str| {
        s["log"].as_array().is_some_and(|l| {
            l.iter()
                .any(|x| x.as_str().is_some_and(|x| x.starts_with(prefix)))
        })
    };
    wait_state(
        &mut mcp,
        "게임 스키마",
        Duration::from_secs(300),
        |s| logged(s, "게임 스키마 갱신:") || logged(s, "게임 스키마 최신"),
    )?;
    let state = mcp.tool("editor_state", &json!({ "entity": "player" }))?;
    let player = state["components"]["Player"].as_str().unwrap_or_default();
    if state["game"] != NAME || !player.contains("speed") {
        bail!("에디터가 게임·Player 컴포넌트를 찾지 못함: {state}");
    }
    mcp.tool("editor_play", &json!({}))?;
    wait_state(&mut mcp, "Play", Duration::from_secs(300), |s| {
        s["play"] == "Running"
    })?;
    mcp.tool("editor_stop", &json!({}))?;
    println!("    에디터: --game 없이 `{NAME}` 인식, Player 스키마, Play → Stop");
    Ok(())
}

/// `out`을 비우고 그 안에 엔진을 경로로 가리키는 새 프로젝트 `name`을 만든다 (엔진 빌드 공유).
///
/// 빌드 폴더를 함께 쓰므로 스모크마다 이름이 달라야 한다.
pub(crate) fn new_project(root: &Path, out: &Path, name: &str) -> Result<std::path::PathBuf> {
    let _ = std::fs::remove_dir_all(out);
    std::fs::create_dir_all(out)?;
    let project = out.join(name);
    run_in(
        out,
        root,
        &exe(root, "rengine"),
        &["new", name, "--engine-path", path_str(root)?],
    )?;
    share_engine_builds(&project, root)?;
    Ok(project)
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &[
            "build",
            "--quiet",
            "-p",
            "engine_cli",
            "-p",
            "engine_editor",
            "-p",
            "engine_mcp",
        ],
    )?;
    let out = out.join("m68");
    let project = new_project(root, &out, NAME)?;
    let rengine = exe(root, "rengine");

    let cargo = Path::new(env!("CARGO"));
    run_in(&project, root, cargo, &["test", "--quiet"])?;
    println!("    cargo test: 시나리오 테스트 통과 (Rust 이동, Luau 스크립트)");
    run_in(&project, root, &rengine, &["asset", "check", "assets"])?;
    run_in(
        &project,
        root,
        &rengine,
        &["package", "--debug", "--no-zip", "--frames", "30"],
    )?;
    let packed = project.join("target/dist").join(NAME);
    if !packed.join("assets/scenes/main.scene.ron").exists() {
        bail!("묶음에 씬이 없음: {}", packed.display());
    }
    println!("    rengine asset check·package: 게임 이름 없이 통과");
    editor_play(&project, root, &out)
}
