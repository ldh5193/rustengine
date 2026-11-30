//! M14 AI 쪽 확인: AI가 MCP로 독립 에디터를 조작한다 (사람의 UI와 같은 `Action` 경로).
//!
//! ```text
//! rengine-editor --headless --offscreen --remote 0 --game dodge  ◄── engine_mcp ◄── 이 테스트 (= AI 에이전트)
//!   ① 게임 스키마 갱신 (dodge를 한 번 돌려 받음) → 씬 사본 열기 → 엔티티 9개, 게임 컴포넌트(Player)가 스키마에 있음
//!   ② player 고르기 → UI 스크린숏: 인스펙터·기즈모가 그려짐
//!   ③ Transform 바꾸기 → 값 확인 → Undo → 원래대로, 바뀜 표시 꺼짐
//!   ④ coin.png를 (50, 50)에 놓기 → 화면 그 자리에 동전 색 → 복제·지우기·부모 바꾸기
//!   ⑤ 저장 → 바꾸지 않은 엔티티와 주석은 원본 줄 그대로
//!   ⑥ Play → 게임이 편집한 문서로 뜸 (놓은 coin이 게임 월드에 있음) → Stop → 문서 그대로
//! ```

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde_json::{Value as Json, json};

use crate::m3_smoke::pixel;
use crate::mcp_smoke::{KillOnDrop, Mcp, exe, start_bridge, wait_for};
use crate::path_str;

fn connect(root: &Path, info: &Path, name: &str) -> Result<Mcp> {
    let mut mcp = start_bridge(root, info)?;
    mcp.request(
        "initialize",
        &json!({ "protocolVersion": "2025-06-18", "capabilities": {},
                 "clientInfo": { "name": name, "version": "0" } }),
    )?;
    mcp.notify("notifications/initialized")?;
    Ok(mcp)
}

fn keys(state: &Json) -> Vec<String> {
    state["entities"].as_array().map_or_default(|a| {
        a.iter()
            .filter_map(|e| e["key"].as_str().map(str::to_owned))
            .collect()
    })
}

fn wait_state(
    mcp: &mut Mcp,
    what: &str,
    timeout: Duration,
    done: impl Fn(&Json) -> bool,
) -> Result<Json> {
    let started = Instant::now();
    loop {
        let state = mcp.tool("editor_state", &json!({}))?;
        if done(&state) {
            return Ok(state);
        }
        if started.elapsed() > timeout {
            bail!("{what}: {timeout:?} 안에 되지 않음 — {state}");
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

fn shot(mcp: &mut Mcp, path: &Path) -> Result<()> {
    let _ = std::fs::remove_file(path);
    mcp.tool(
        "render_screenshot",
        &json!({ "path": path_str(path)?, "ui": true }),
    )?;
    mcp.tool("editor_state", &json!({}))?; // 한 프레임 흘려보냄
    wait_for(path, Duration::from_secs(10))
}

#[expect(clippy::too_many_lines, reason = "시나리오 한 편")]
pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &[
            "build",
            "--quiet",
            "-p",
            "engine_editor",
            "-p",
            "engine_mcp",
            "-p",
            "dodge",
        ],
    )?;
    let out = out.join("m14");
    std::fs::create_dir_all(&out)?;
    let original = std::fs::read_to_string(root.join("assets/scenes/dodge.scene.ron"))?;
    let scene = out.join("dodge.scene.ron");
    std::fs::write(&scene, &original)?;
    let info = out.join("remote.json");
    let _ = std::fs::remove_file(&info);
    let editor = Command::new(exe(root, "rengine-editor"))
        .args(["--headless", "--offscreen", "--size", "1280x720"])
        .args(["--game", "dodge", "--schema-refresh"])
        .args(["--remote", "0", "--remote-info", path_str(&info)?])
        .args(["--log-dir", path_str(&out.join("logs"))?])
        .args(["--journal-dir", path_str(&out.join("journal"))?])
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("rengine-editor 실행 실패")?;
    let mut editor = KillOnDrop(editor);
    wait_for(&info, Duration::from_secs(30))?;
    let mut mcp = connect(root, &info, "xtask-m14")?;

    // ① 스키마·열기
    wait_state(
        &mut mcp,
        "게임 스키마 갱신",
        Duration::from_secs(180),
        |s| {
            s["log"].as_array().is_some_and(|l| {
                l.iter().any(|x| {
                    x.as_str()
                        .is_some_and(|x| x.starts_with("게임 스키마 갱신:"))
                })
            })
        },
    )?;
    let state = mcp.tool("editor_open", &json!({ "path": path_str(&scene)? }))?;
    let opened = keys(&state);
    if opened.len() != 14 || !opened.iter().any(|k| k == "player") {
        bail!("dodge 씬 엔티티가 이상함: {opened:?}");
    }
    let player = mcp.tool("editor_state", &json!({ "entity": "player" }))?;
    let player_ron = player["components"]["Player"].as_str().unwrap_or("");
    if !player_ron.contains("speed") {
        bail!("게임 컴포넌트 Player의 필드를 스키마로 채우지 못함: {player}");
    }

    // ② 선택 + UI
    mcp.tool(
        "editor_view",
        &json!({ "mode": "2d", "x": 0.0, "y": 0.0, "zoom": 2.0 }),
    )?;
    mcp.tool("editor_select", &json!({ "key": "player" }))?;
    let selected_png = out.join("selected.png");
    shot(&mut mcp, &selected_png)?;

    // ③ 편집 → Undo
    mcp.tool(
        "editor_set",
        &json!({ "key": "player", "component": "Transform", "value": "(translation: (x: 100.0))" }),
    )?;
    let moved = mcp.tool("editor_state", &json!({ "entity": "player" }))?;
    let transform = moved["components"]["Transform"].as_str().unwrap_or("");
    if !transform.contains("x: 100.0") || !transform.contains("y: -60.0") {
        bail!("Transform 편집이 다른 필드를 건드림: {transform}");
    }
    let undone = mcp.tool("editor_undo", &json!({}))?;
    if undone["dirty"] != false || undone["redo"].as_array().is_none_or(|r| r.len() != 1) {
        bail!("Undo 뒤 상태가 이상함: {undone}");
    }

    // ④ 에셋 놓기 → 화면
    let placed = mcp.tool(
        "editor_place",
        &json!({ "asset": "images/coin.png", "x": 50.0, "y": 50.0, "z": 5.0 }),
    )?;
    let coin = placed["selected"]
        .as_str()
        .context("놓은 엔티티 키")?
        .to_owned();
    mcp.tool("editor_select", &json!({}))?;
    let placed_png = out.join("placed.png");
    shot(&mut mcp, &placed_png)?;
    // 화면 가운데(640, 360) = 월드 (0, 0), 배율 2 → (50, 50)은 (740, 260)
    let at = pixel(&placed_png, 740, 260)?;
    if !(at[0] > 200 && at[1] > 150 && at[2] < 140) {
        bail!("놓은 동전 자리에 동전 색이 아님: {at:?}");
    }
    mcp.tool("editor_duplicate", &json!({ "key": "slime_a" }))?;
    mcp.tool("editor_delete", &json!({ "key": "coin_3" }))?;
    let state = mcp.tool(
        "editor_reparent",
        &json!({ "key": coin, "parent": "player" }),
    )?;
    let undo_count = state["undo"].as_array().map_or(0, Vec::len);

    // ⑤ 저장: 바꾸지 않은 줄은 그대로
    mcp.tool("editor_save", &json!({}))?;
    let saved = std::fs::read_to_string(&scene)?;
    for line in original
        .lines()
        .filter(|l| l.trim_start().starts_with("//"))
    {
        if !saved.contains(line) {
            bail!("주석이 사라짐: {line}");
        }
    }
    let kept = original
        .lines()
        .filter(|l| l.contains("\"Sprite\"") && l.contains("ship.png"))
        .all(|l| saved.contains(l));
    if !kept || saved.contains("\"coin_3\"") || !saved.contains("\"slime_a_2\"") {
        bail!("저장 결과가 기대와 다름:\n{saved}");
    }

    // ⑥ Play → 게임에 편집이 들어갔는지 → Stop
    mcp.tool("editor_play", &json!({}))?;
    wait_state(&mut mcp, "Play 실행", Duration::from_secs(180), |s| {
        s["play"] == "Running"
    })?;
    let game_info = root.join(".engine/editor/play-remote.json");
    wait_for(&game_info, Duration::from_secs(30))?;
    let mut game = connect(root, &game_info, "xtask-m14-game")?;
    let found = game.tool("entity_get", &json!({ "entity": "coin" }))?;
    if !found.to_string().contains("coin.png") {
        bail!("Play한 게임에 놓은 동전이 없음: {found}");
    }
    let game_frame = found["frame"].as_u64().unwrap_or(0);
    drop(game);
    let stopped = mcp.tool("editor_stop", &json!({}))?;
    if stopped["play"] != "Stopped" || stopped["dirty"] != false || keys(&stopped).len() != 15 {
        bail!("Stop 뒤 문서가 바뀜: {stopped}");
    }

    mcp.tool("engine_exit", &json!({}))?;
    let status = editor.0.wait()?;
    if !status.success() {
        bail!("에디터 종료 상태 {status}");
    }
    println!(
        "    M14 에디터 (AI): 게임 스키마 갱신 → dodge 열기 (엔티티 14, Player 필드 스키마로) → Transform 편집·Undo → coin.png 놓기 (740,260) 픽셀 {at:?} → 복제·지우기·부모 변경 (Undo {undo_count}칸) → 저장: 주석·안 바꾼 줄 그대로 → Play: 게임 프레임 {game_frame}에 놓은 coin 있음 → Stop: 문서 그대로"
    );
    Ok(())
}
