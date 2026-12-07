//! M16 AI 스모크: MCP로 게임 UI를 읽고, 스크린숏으로 보고, 버튼을 누른다.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value as Json, json};

use crate::m3_smoke::pixel;
use crate::mcp_smoke::{KillOnDrop, Mcp, exe, start_bridge, wait_for};
use crate::path_str;

const WIDTH: u32 = 960;
const HEIGHT: u32 = 540;

fn node<'a>(tree: &'a Json, key: &str) -> Result<&'a Json> {
    tree["nodes"]
        .as_array()
        .and_then(|nodes| nodes.iter().find(|n| n["key"] == key))
        .with_context(|| format!("UI 노드 `{key}` 없음: {tree}"))
}

/// `[x, y, w, h]`
fn rect(node: &Json) -> Result<[f64; 4]> {
    let r = node["rect"].as_array().context("rect")?;
    let get = |i: usize| r.get(i).and_then(Json::as_f64).context("rect 값");
    Ok([get(0)?, get(1)?, get(2)?, get(3)?])
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "화면 좌표 (0..해상도)"
)]
fn at(x: f64, y: f64) -> (u32, u32) {
    (x as u32, y as u32)
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "dodge", "-p", "engine_mcp"],
    )?;
    let out = out.join("m16");
    let _ = std::fs::remove_dir_all(&out);
    let info = out.join("remote.json");
    let _ = std::fs::remove_file(&info);
    let shot = out.join("hud.png");
    let game = Command::new(exe(root, "dodge"))
        .args(["--headless", "--offscreen"])
        .args(["--size", &format!("{WIDTH}x{HEIGHT}")])
        .args(["--remote", "0", "--remote-info", path_str(&info)?])
        .args(["--log-dir", path_str(&out.join("logs"))?])
        .args(["--journal-dir", path_str(&out.join("journal"))?])
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("dodge 실행 실패")?;
    let mut game = KillOnDrop(game);
    wait_for(&info, Duration::from_secs(30))?;
    let mut mcp = start_bridge(root, &info)?;
    mcp.request(
        "initialize",
        &json!({ "protocolVersion": "2025-06-18", "capabilities": {},
                 "clientInfo": { "name": "xtask-m16", "version": "0" } }),
    )?;
    mcp.notify("notifications/initialized")?;
    mcp.tool("time_pause", &json!({}))?;
    mcp.tool("time_step", &json!({ "frames": 2 }))?;

    let tree = mcp.tool("ui_tree", &json!({}))?;
    if node(&tree, "hud/coins")?["text"] != "동전 0" {
        bail!("hud/coins 글자가 다름: {tree}");
    }
    if tree["errors"] != json!([]) {
        bail!("바인딩 오류: {}", tree["errors"]);
    }
    let hud = rect(node(&tree, "hud")?)?;
    if (hud[0], hud[1]) != (12.0, 12.0) || hud[2] < 100.0 {
        bail!("hud 상자 위치·크기가 예상과 다름: {hud:?}");
    }
    let button = rect(node(&tree, "hud/reset")?)?;

    screenshot(&mut mcp, &shot)?;
    let (bx, by) = at(button[0] + 3.0, button[1] + button[3] / 2.0);
    let button_px = pixel(&shot, bx, by)?;
    let (ox, oy) = at(hud[0] + hud[2] + 40.0, hud[1] + 6.0);
    let outside_px = pixel(&shot, ox, oy)?;
    if !(button_px[2] > 120 && button_px[2] > button_px[0] + 60) {
        bail!("버튼 자리 ({bx},{by}) 픽셀이 버튼 색이 아님: {button_px:?} (바깥 {outside_px:?})");
    }
    if button_px == outside_px {
        bail!("UI가 스크린숏에 찍히지 않음: 버튼 {button_px:?} = 바깥 {outside_px:?}");
    }
    let graph = mcp.tool("render_graph", &json!({}))?;
    let ui_pass = graph["passes"]
        .as_array()
        .and_then(|p| p.iter().find(|p| p["name"] == "ui_game"))
        .with_context(|| format!("render_graph에 ui_game 패스 없음: {graph}"))?;
    if ui_pass["draws"].as_u64().unwrap_or(0) == 0 {
        bail!("ui_game 패스 그리기 0: {ui_pass}");
    }

    mcp.tool(
        "component_set",
        &json!({ "entity": "Player", "component": "Player", "path": "coins", "value": 7 }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 1 }))?;
    let tree = mcp.tool("ui_tree", &json!({}))?;
    if node(&tree, "hud/coins")?["text"] != "동전 7" {
        bail!("바인딩이 따라오지 않음: {}", node(&tree, "hud/coins")?);
    }

    let (cx, cy) = (button[0] + button[2] / 2.0, button[1] + button[3] / 2.0);
    let hit = mcp.tool("ui_hit", &json!({ "x": cx, "y": cy }))?;
    if hit["button"] != "hud/reset" {
        bail!("버튼 가운데 히트가 다름: {hit}");
    }
    mcp.tool("ui_click", &json!({ "node": "hud/reset" }))?;
    mcp.tool("time_step", &json!({ "frames": 3 }))?;
    let player = mcp.tool("entity_get", &json!({ "entity": "Player" }))?;
    let coins = &player["components"]["Player"]["coins"];
    let tree = mcp.tool("ui_tree", &json!({}))?;
    if coins != 0 || tree["last_command"] != "hud/reset → dodge.reset: ok" {
        bail!(
            "버튼이 dodge.reset을 실행하지 않음: coins {coins}, {}",
            tree["last_command"]
        );
    }

    mcp.tool("engine_exit", &json!({}))?;
    let status = game.0.wait()?;
    if !status.success() {
        bail!("dodge 종료 상태 {status}");
    }
    println!(
        "    M16 시나리오 (AI): ui_tree hud {}개 노드, 스크린숏 버튼 픽셀 {button_px:?} (바깥 {outside_px:?}), ui_game 그리기 {}, 바인딩 동전 0 → 7, ui_click hud/reset → 동전 0",
        tree["nodes"].as_array().map_or(0, Vec::len),
        ui_pass["draws"]
    );
    Ok(())
}

fn screenshot(mcp: &mut Mcp, path: &Path) -> Result<()> {
    let _ = std::fs::remove_file(path);
    mcp.tool("render_screenshot", &json!({ "path": path_str(path)? }))?;
    // 파일이 써진 뒤 실행되는 명령으로 기다린다.
    mcp.tool("stats_frame", &json!({}))?;
    wait_for(path, Duration::from_secs(10))
}
