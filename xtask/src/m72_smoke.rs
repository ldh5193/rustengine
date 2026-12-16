//! M72 스모크: 에디터의 모양 표시·로컬 기즈모·빠른 열기·자동 저장 복구·실행 중 보기·배포 묶음·문제 목록을 명령으로 돌린다.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value as Json, json};

use crate::m68_smoke::new_project;
use crate::mcp_smoke::{KillOnDrop, Mcp, exe};
use crate::smoke_util::{Remote, quiet, spawn_remote, wait_state};

fn expect(ok: bool, what: &str, got: &Json) -> Result<()> {
    if ok { Ok(()) } else { bail!("{what}: {got}") }
}

fn near(value: &Json, want: f64) -> bool {
    value.as_f64().is_some_and(|v| (v - want).abs() < 0.01)
}

/// 에디터를 헤드리스로 띄우고 게임 스키마를 읽을 때까지 기다린다.
fn launch(root: &Path, out: &Path, project: &Path) -> Result<(KillOnDrop, Mcp)> {
    let mut editor = Command::new(exe(root, "rengine-editor"));
    quiet(&mut editor, project);
    editor
        .env("CARGO_TARGET_DIR", root.join("target"))
        .args(["--headless", "--offscreen", "--size", "1280x720"])
        .args(["--scene", "scenes/main.scene.ron"]);
    let remote = Remote {
        info: "editor.json",
        ..Remote::new("xtask-m72")
    };
    let (process, mut mcp) = spawn_remote(&mut editor, root, out, &remote)?;
    let logged = |s: &Json, prefix: &str| {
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
    Ok((process, mcp))
}

/// 엔티티의 `Transform` 위치 (x, y).
fn position(mcp: &mut Mcp, key: &str) -> Result<(f64, f64)> {
    let state = mcp.tool("editor_state", &json!({ "entity": key }))?;
    let text = state["components"]["Transform"]
        .as_str()
        .context("Transform 값")?;
    let inner = text
        .split_once("translation: (")
        .and_then(|(_, rest)| rest.split_once(')'))
        .map(|(inner, _)| inner)
        .with_context(|| format!("translation이 없음: {text}"))?;
    let axis: Vec<f64> = inner
        .split(',')
        .filter_map(|part| part.split_once(':')?.1.trim().parse().ok())
        .collect();
    match axis.as_slice() {
        [x, y, ..] => Ok((*x, *y)),
        _ => bail!("translation을 읽지 못함: {text}"),
    }
}

/// 카메라 영역과 빛 범위가 모양으로 나오고 표시 범위가 저장된다.
fn helpers(mcp: &mut Mcp, project: &Path) -> Result<()> {
    let s = mcp.tool("editor_helpers", &json!({ "show": "all" }))?;
    let camera = s["helpers"]
        .as_array()
        .and_then(|h| h.iter().find(|h| h["key"] == "camera"))
        .cloned()
        .unwrap_or(Json::Null);
    let width = camera["max"][0].as_f64().unwrap_or(0.0) - camera["min"][0].as_f64().unwrap_or(0.0);
    let height =
        camera["max"][1].as_f64().unwrap_or(0.0) - camera["min"][1].as_f64().unwrap_or(0.0);
    expect(
        camera["kind"] == "camera"
            && (width - 1280.0 / 3.0).abs() < 0.01
            && (height - 240.0).abs() < 0.01,
        "카메라 영역 (zoom 3 → 426.67×240)",
        &s,
    )?;
    mcp.tool(
        "editor_set",
        &json!({ "key": "gem", "component": "PointLight", "value": "(range: 3.0)" }),
    )?;
    let s = mcp.tool("editor_helpers", &json!({ "key": "gem" }))?;
    let light = &s["helpers"][0];
    expect(
        light["kind"] == "light"
            && near(&light["min"][1], 27.0)
            && near(&light["max"][1], 33.0)
            && near(&light["max"][0], 3.0),
        "빛 범위 (gem y=30, range 3)",
        &s,
    )?;
    mcp.tool("editor_undo", &json!({}))?;
    let saved = std::fs::read_to_string(project.join(".engine/editor/settings.json"))?;
    if !saved.contains("\"helpers\": \"all\"") {
        bail!("모양 표시 범위가 설정 파일에 없음: {saved}");
    }
    println!("    모양 표시: 카메라 영역 {width:.1}×{height:.0}, 빛 범위 ±3, 표시 범위 저장");
    Ok(())
}

/// 돌아간 엔티티를 로컬 축으로 옮기면 돌아간 방향으로, 월드 축으로 옮기면 월드 방향으로 간다.
fn gizmo(mcp: &mut Mcp) -> Result<()> {
    let (x0, y0) = position(mcp, "player")?;
    mcp.tool(
        "editor_gizmo",
        &json!({ "mode": "rotate", "key": "player", "axis": 2, "amount": 90.0 }),
    )?;
    let s = mcp.tool(
        "editor_gizmo",
        &json!({ "mode": "move", "space": "local", "key": "player", "axis": 0, "amount": 10.0 }),
    )?;
    expect(s["gizmo"]["space"] == "local", "기준 축", &s)?;
    let (x1, y1) = position(mcp, "player")?;
    if (x1 - x0).abs() > 0.01 || (y1 - y0 - 10.0).abs() > 0.01 {
        bail!("로컬 X 이동이 돌아간 방향(+y)으로 가지 않음: ({x0}, {y0}) → ({x1}, {y1})");
    }
    mcp.tool(
        "editor_gizmo",
        &json!({ "space": "world", "key": "player", "axis": 0, "amount": 10.0 }),
    )?;
    let (x2, y2) = position(mcp, "player")?;
    if (x2 - x1 - 10.0).abs() > 0.01 || (y2 - y1).abs() > 0.01 {
        bail!("월드 X 이동이 +x로 가지 않음: ({x1}, {y1}) → ({x2}, {y2})");
    }
    let mut s = Json::Null;
    for _ in 0..3 {
        s = mcp.tool("editor_undo", &json!({}))?;
    }
    expect(s["dirty"] == false, "기즈모 이동 Undo 3번", &s)?;
    println!(
        "    기즈모: 90° 돌린 뒤 로컬 X +10 → y +10, 월드 X +10 → x +10, Undo 3번으로 원래대로"
    );
    Ok(())
}

/// 이름 일부로 엔티티·에셋을 찾아 간다.
fn quick_open(mcp: &mut Mcp) -> Result<()> {
    let s = mcp.tool("editor_quick_open", &json!({ "query": "gem", "pick": 0 }))?;
    expect(
        s["results"][0]["kind"] == "entity" && s["selected"] == "gem",
        "엔티티 찾아 고르기",
        &s,
    )?;
    let s = mcp.tool("editor_quick_open", &json!({ "query": "main.sc" }))?;
    expect(
        s["results"][0]["target"] == "scenes/main.scene.ron",
        "씬 찾기",
        &s,
    )?;
    let s = mcp.tool("editor_quick_open", &json!({ "query": "bob", "pick": 0 }))?;
    let state = mcp.tool("editor_state", &json!({}))?;
    expect(
        state["code"]["active"] == "scripts/bob.luau",
        "스크립트를 코드 편집기로",
        &s,
    )?;
    mcp.tool(
        "editor_code",
        &json!({ "op": "close", "path": "scripts/bob.luau" }),
    )?;
    println!("    빠른 열기: gem → 엔티티 선택, main.sc → 씬, bob → 코드 편집기");
    Ok(())
}

/// 저장하지 않은 채 에디터가 죽어도 다음 실행에서 사본으로 복구한다.
fn autosave(
    root: &Path,
    out: &Path,
    project: &Path,
    mut mcp: Mcp,
    process: KillOnDrop,
) -> Result<(KillOnDrop, Mcp)> {
    mcp.tool(
        "editor_set",
        &json!({ "key": "player", "component": "Player", "value": "(speed: 555.0)" }),
    )?;
    let s = mcp.tool("editor_autosave", &json!({ "op": "now" }))?;
    let file = s["autosave"]["file"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    if s["autosave"]["exists"] != true || !Path::new(&file).is_file() {
        bail!("자동 저장 사본이 없음: {s}");
    }
    drop(mcp);
    drop(process);
    let scene = std::fs::read_to_string(project.join("assets/scenes/main.scene.ron"))?;
    if scene.contains("555") {
        bail!("저장하지 않았는데 씬 파일이 바뀜");
    }

    let (process, mut mcp) = launch(root, out, project)?;
    let s = mcp.tool("editor_autosave", &json!({}))?;
    let state = mcp.tool("editor_state", &json!({}))?;
    expect(
        s["autosave"]["pending"] == true && state["dialog"] == "Recover",
        "다시 열면 복구를 물음",
        &json!([s, state]),
    )?;
    let s = mcp.tool("editor_autosave", &json!({ "op": "recover" }))?;
    let state = mcp.tool("editor_state", &json!({ "entity": "player" }))?;
    let speed = state["components"]["Player"].as_str().unwrap_or_default();
    expect(
        speed.contains("555") && state["dirty"] == true && s["autosave"]["pending"] == false,
        "복구한 값",
        &state,
    )?;
    mcp.tool("editor_save", &json!({}))?;
    let mut exists = true;
    for _ in 0..50 {
        exists = mcp.tool("editor_autosave", &json!({}))?["autosave"]["exists"] == true;
        if !exists {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    if exists {
        bail!("저장한 뒤에도 자동 저장 사본이 남음: {file}");
    }
    println!(
        "    자동 저장: 사본 쓰기 → 에디터 강제 종료 → 다시 열어 복구(speed 555) → 저장하면 사본 삭제"
    );
    Ok((process, mcp))
}

/// Play 중인 게임의 값을 읽고 고친다. 씬 문서는 그대로다.
fn live(mcp: &mut Mcp) -> Result<()> {
    mcp.tool("editor_play", &json!({}))?;
    wait_state(mcp, "Play", Duration::from_secs(300), |s| {
        s["play"] == "Running"
    })?;
    let mut s = Json::Null;
    for _ in 0..100 {
        s = mcp.tool("editor_live", &json!({ "op": "get", "entity": "player" }))?;
        if !s["live"]["components"]["Player"].is_null() {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let count = s["live"]["count"].as_u64().unwrap_or(0);
    expect(
        count >= 3 && near(&s["live"]["components"]["Player"]["speed"], 555.0),
        "게임 엔티티 목록과 Player 값",
        &s["live"],
    )?;
    let s = mcp.tool(
        "editor_live",
        &json!({ "op": "set", "entity": "player", "component": "Player", "path": "speed", "value": 777.0 }),
    )?;
    expect(
        near(&s["live"]["components"]["Player"]["speed"], 777.0),
        "게임 값 바꾸기",
        &s["live"],
    )?;
    let state = mcp.tool("editor_state", &json!({ "entity": "player" }))?;
    let doc = state["components"]["Player"].as_str().unwrap_or_default();
    expect(
        doc.contains("555") && !doc.contains("777") && state["dirty"] == false,
        "씬 문서는 그대로",
        &state,
    )?;
    mcp.tool("editor_stop", &json!({}))?;
    println!(
        "    실행 중 보기: 게임 엔티티 {count}개, Player.speed 555 → 777 (씬 문서는 555 그대로)"
    );
    Ok(())
}

/// 메뉴의 배포 묶음 만들기가 뒤에서 돌아 끝난다.
fn package(mcp: &mut Mcp) -> Result<()> {
    let s = mcp.tool("editor_package", &json!({ "debug": true }))?;
    expect(s["packaging"] == true, "묶기 시작", &s)?;
    let s = wait_state(mcp, "배포 묶음", Duration::from_mins(15), |s| {
        s["packaging"] == false && !s["package_ok"].is_null()
    })?;
    if s["package_ok"] != true {
        let log = mcp.tool("editor_log", &json!({ "filter": "[묶기]" }))?;
        bail!("배포 묶음 실패: {log}");
    }
    let log = mcp.tool("editor_log", &json!({ "filter": "[묶기]" }))?;
    let lines = log["lines"].as_array().map_or(0, Vec::len);
    if lines == 0 {
        bail!("묶기 출력이 로그에 없음");
    }
    println!("    배포 묶음: 뒤에서 만들기 성공, 출력 {lines}줄이 로그에");
    Ok(())
}

/// 깨진 에셋 참조가 문제 목록에 뜨고, 고르면 그 엔티티로 간다.
fn problems(mcp: &mut Mcp) -> Result<()> {
    mcp.tool("editor_select", &json!({}))?;
    let s = mcp.tool("editor_problems", &json!({}))?;
    expect(s["count"] == 0, "처음에는 문제 없음", &s)?;
    mcp.tool(
        "editor_asset_delete",
        &json!({ "path": "scripts/bob.luau" }),
    )?;
    let s = mcp.tool("editor_problems", &json!({ "select": 0 }))?;
    let first = &s["problems"][0];
    expect(
        s["count"] == 1
            && first["key"] == "gem"
            && first["at"].as_str().is_some_and(|a| a.contains("Script"))
            && s["selected"] == "gem",
        "깨진 스크립트 참조",
        &s,
    )?;
    println!(
        "    문제 목록: 스크립트를 지우자 `gem  {}` 1건, 고르면 gem 선택",
        first["at"].as_str().unwrap_or_default()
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
    let out = out.join("m72");
    let project = new_project(root, &out, "toolgame")?;
    let (process, mut mcp) = launch(root, &out, &project)?;
    helpers(&mut mcp, &project)?;
    gizmo(&mut mcp)?;
    quick_open(&mut mcp)?;
    let (_process, mut mcp) = autosave(root, &out, &project, mcp, process)?;
    let result = live(&mut mcp);
    if result.is_err() {
        let _ = mcp.tool("editor_stop", &json!({}));
    }
    result?;
    package(&mut mcp)?;
    problems(&mut mcp)
}
