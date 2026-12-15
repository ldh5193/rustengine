//! M69 스모크: 에디터의 사람용 편집 기능(키 바꾸기·복사·사각형 선택·스냅·에셋 파일)과 코드 편집기·코드 반영을 명령으로 돌린다.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value as Json, json};

use crate::m68_smoke::{new_project, run_in};
use crate::mcp_smoke::{Mcp, exe};
use crate::smoke_util::{Remote, quiet, spawn_remote, wait_state};

fn keys(state: &Json) -> Vec<String> {
    state["entities"].as_array().map_or_else(Vec::new, |rows| {
        rows.iter()
            .filter_map(|r| r["key"].as_str().map(str::to_owned))
            .collect()
    })
}

fn expect(ok: bool, what: &str, state: &Json) -> Result<()> {
    if ok { Ok(()) } else { bail!("{what}: {state}") }
}

/// 키 바꾸기, 복사·붙여넣기, 사각형 선택, 스냅 설정.
fn editing(mcp: &mut Mcp, project: &Path) -> Result<()> {
    let before = keys(&mcp.tool("editor_state", &json!({}))?);
    let s = mcp.tool("editor_rename", &json!({ "key": "player", "to": "hero" }))?;
    expect(keys(&s).contains(&"hero".to_owned()), "키 바꾸기", &s)?;
    let s = mcp.tool("editor_undo", &json!({}))?;
    expect(keys(&s) == before, "키 바꾸기 Undo", &s)?;

    mcp.tool("editor_copy", &json!({ "keys": ["player", "gem"] }))?;
    let s = mcp.tool("editor_paste", &json!({}))?;
    expect(keys(&s).len() == before.len() + 2, "붙여넣기", &s)?;
    let pasted = s["selection"].as_array().map_or(0, Vec::len);
    expect(pasted == 2, "붙여넣은 것 선택", &s)?;
    let s = mcp.tool("editor_undo", &json!({}))?;
    expect(
        keys(&s) == before && s["dirty"] == false,
        "붙여넣기 Undo",
        &s,
    )?;

    let s = mcp.tool(
        "editor_select_rect",
        &json!({ "rect": [0.0, 0.0, 1280.0, 720.0] }),
    )?;
    let picked = s["selection"].as_array().map_or(0, Vec::len);
    expect(picked >= 2, "사각형 선택", &s)?;

    let s = mcp.tool("editor_snap", &json!({ "always": true, "move_2d": 16.0 }))?;
    expect(
        s["snap"]["always"] == true && s["snap"]["move_2d"] == 16.0,
        "스냅",
        &s,
    )?;
    let saved = std::fs::read_to_string(project.join(".engine/editor/settings.json"))?;
    if !saved.contains("\"move_2d\": 16") {
        bail!("스냅이 설정 파일에 없음: {saved}");
    }
    println!("    편집: 키 바꾸기·복사 2개→붙여넣기(Undo 1번)·사각형 선택 {picked}개·스냅 저장");
    Ok(())
}

fn code_error(state: &Json, path: &str) -> Option<Json> {
    state["code"]["files"]
        .as_array()?
        .iter()
        .find(|f| f["path"] == path)
        .map(|f| f["error"].clone())
}

/// 새 스크립트, 코드 편집기 문법 검사, 에셋 옮기기(참조 고침)·들여오기·지우기.
fn assets(mcp: &mut Mcp, root: &Path, project: &Path) -> Result<()> {
    let dir = project.join("assets");
    mcp.tool(
        "editor_asset_create",
        &json!({ "kind": "script", "path": "scripts/spin" }),
    )?;
    if !dir.join("scripts/spin.luau.meta").exists() {
        bail!("새 스크립트의 .meta가 없음");
    }
    let code = |mcp: &mut Mcp, op: &str, text: Option<&str>| {
        mcp.tool(
            "editor_code",
            &json!({ "op": op, "path": "scripts/spin.luau", "text": text }),
        )
    };
    code(
        mcp,
        "set",
        Some("local M = {}\nfunction M.on_update(self, dt\nreturn M\n"),
    )?;
    let s = code(mcp, "save", None)?;
    let error = code_error(&s, "scripts/spin.luau").unwrap_or(Json::Null);
    expect(error["line"] == 3, "문법 오류 줄", &s)?;
    let line = error["line"].clone();
    code(
        mcp,
        "set",
        Some("local M = {}\nfunction M.on_update(self, dt)\nend\nreturn M\n"),
    )?;
    let s = code(mcp, "save", None)?;
    expect(
        code_error(&s, "scripts/spin.luau") == Some(Json::Null),
        "고친 뒤 오류 없음",
        &s,
    )?;
    code(mcp, "close", None)?;

    mcp.tool(
        "editor_asset_move",
        &json!({ "from": "scripts/bob.luau", "to": "scripts/bobbing.luau" }),
    )?;
    let scene = std::fs::read_to_string(dir.join("scenes/main.scene.ron"))?;
    if !scene.contains("scripts/bobbing.luau") || !dir.join("scripts/bobbing.luau.meta").exists() {
        bail!("옮긴 스크립트의 참조·meta가 따라오지 않음");
    }
    run_in(
        project,
        root,
        &exe(root, "rengine"),
        &["asset", "check", "assets"],
    )?;

    let outside = project.join("notes.luau");
    std::fs::write(&outside, "return {}\n")?;
    mcp.tool(
        "editor_asset_import",
        &json!({ "files": [outside.display().to_string()], "folder": "scripts" }),
    )?;
    if !dir.join("scripts/notes.luau").exists() {
        bail!("들여온 파일이 없음");
    }
    let s = mcp.tool(
        "editor_asset_delete",
        &json!({ "path": "scripts/notes.luau" }),
    )?;
    if dir.join("scripts/notes.luau").exists() || s["references"] != 0 {
        bail!("에셋 지우기 실패: {}", s["messages"]);
    }
    let s = mcp.tool(
        "editor_asset_delete",
        &json!({ "path": "scripts/spin.luau" }),
    )?;
    expect(
        !dir.join("scripts/spin.luau.meta").exists(),
        "meta 지우기",
        &s,
    )?;
    println!(
        "    에셋·코드: 새 스크립트, 문법 오류 {line}줄 표시→고침, 옮기기(씬 참조 고침, asset check 통과), 들여오기, 지우기"
    );
    Ok(())
}

/// 명령 입력줄로 게임의 `player`를 읽는다.
fn player(mcp: &mut Mcp) -> Result<String> {
    let s = mcp.tool(
        "editor_console",
        &json!({ "line": "entity.get {\"entity\": \"player\"}" }),
    )?;
    Ok(s["messages"].as_array().map_or_else(String::new, |m| {
        m.iter()
            .filter_map(Json::as_str)
            .collect::<Vec<_>>()
            .join("\n")
    }))
}

/// 게임의 원격 주소가 준비될 때까지 기다려 `player`를 읽는다.
fn player_ready(mcp: &mut Mcp) -> Result<String> {
    for _ in 0..100 {
        let text = player(mcp)?;
        if !text.contains("실행 중인 게임이 없습니다") {
            return Ok(text);
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    bail!("Play 중인 게임의 원격 주소가 준비되지 않음")
}

/// Play 중 Rust 소스를 코드 편집기로 고쳐 저장하면 새 코드로 재시작되고 월드 값은 남는다.
fn reload(mcp: &mut Mcp) -> Result<()> {
    mcp.tool(
        "editor_set",
        &json!({ "key": "player", "component": "Player", "value": "(speed: 321.0)" }),
    )?;
    mcp.tool("editor_play", &json!({}))?;
    wait_state(mcp, "Play", Duration::from_secs(300), |s| {
        s["play"] == "Running"
    })?;
    let before = player_ready(mcp)?;
    if !before.contains("321") || before.contains("jump") {
        bail!("Play 중 명령 입력줄 결과가 이상함: {before}");
    }
    let s = mcp.tool("editor_code", &json!({ "op": "get", "path": "src/lib.rs" }))?;
    let source = s["text"].as_str().context("src/lib.rs 내용")?;
    let field = "    pub speed: f32,\n";
    if !source.contains(field) || !source.contains("Self { speed:") {
        bail!("템플릿 소스가 바뀌어 스모크를 고쳐야 함");
    }
    let edited = source
        .replacen(
            field,
            &format!("{field}    /// 뛰는 힘\n    pub jump: f32,\n"),
            1,
        )
        .replacen("Self { speed:", "Self { jump: 7.0, speed:", 1);
    mcp.tool(
        "editor_code",
        &json!({ "op": "set", "path": "src/lib.rs", "text": edited }),
    )?;
    mcp.tool(
        "editor_code",
        &json!({ "op": "save", "path": "src/lib.rs" }),
    )?;
    let restarted = |s: &Json| {
        s["log"].as_array().is_some_and(|l| {
            l.iter().any(|x| {
                x.as_str()
                    .is_some_and(|x| x.starts_with("코드 반영: 새 코드로"))
            })
        })
    };
    wait_state(mcp, "코드 반영", Duration::from_secs(600), |s| {
        s["reloading"] == false && s["play"] == "Running" && restarted(s)
    })?;
    let after = player_ready(mcp)?;
    if !after.contains("jump") || !after.contains("321") {
        bail!("새 코드(jump)·유지된 값(321)이 보이지 않음: {after}");
    }
    mcp.tool("editor_stop", &json!({}))?;
    println!(
        "    코드 반영: Play 중 src/lib.rs 저장 → 다시 빌드 → 새 필드 jump 보임, speed 321 유지"
    );
    Ok(())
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
    let out = out.join("m69");
    let project = new_project(root, &out, "codegame")?;
    let mut editor = Command::new(exe(root, "rengine-editor"));
    quiet(&mut editor, &project);
    editor
        .env("CARGO_TARGET_DIR", root.join("target"))
        .args(["--headless", "--offscreen", "--size", "1280x720"])
        .args(["--scene", "scenes/main.scene.ron"]);
    let remote = Remote {
        info: "editor.json",
        ..Remote::new("xtask-m69")
    };
    let (_process, mut mcp) = spawn_remote(&mut editor, root, &out, &remote)?;
    wait_state(
        &mut mcp,
        "게임 스키마",
        Duration::from_secs(300),
        |s| {
            s["log"].as_array().is_some_and(|l| {
                l.iter().any(|x| {
                    x.as_str()
                        .is_some_and(|x| x.starts_with("게임 스키마 갱신:"))
                })
            })
        },
    )?;
    editing(&mut mcp, &project)?;
    assets(&mut mcp, root, &project)?;
    let result = reload(&mut mcp);
    if result.is_err() {
        let _ = mcp.tool("editor_stop", &json!({}));
    }
    result
}
