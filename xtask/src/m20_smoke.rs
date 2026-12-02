//! M20 AI 스모크: MCP로 타일을 읽고 칠하고, 스크린숏 픽셀과 공의 위치로 그림·충돌이 따라오는지 확인한다.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::json;

use crate::m3_smoke::pixel;
use crate::m15_smoke::connect;
use crate::mcp_smoke::{KillOnDrop, Mcp, exe, wait_for};
use crate::path_str;

const WIDTH: u32 = 960;
const HEIGHT: u32 = 540;

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "화면 좌표 (0..해상도)"
)]
fn screen(x: f64, y: f64) -> (u32, u32) {
    (
        (f64::from(WIDTH) / 2.0 + x * 3.0) as u32,
        (f64::from(HEIGHT) / 2.0 - y * 3.0) as u32,
    )
}

/// 칸 (x, y)의 가운데 화면 좌표 (맵 왼쪽 위 = 월드 (-160, 90), 칸 16).
fn cell(x: u32, y: u32) -> (u32, u32) {
    screen(
        -160.0 + f64::from(x) * 16.0 + 8.0,
        90.0 - f64::from(y) * 16.0 - 8.0,
    )
}

fn shot(mcp: &mut Mcp, path: &Path) -> Result<()> {
    let _ = std::fs::remove_file(path);
    mcp.tool("render_screenshot", &json!({ "path": path_str(path)? }))?;
    mcp.tool("time_step", &json!({ "frames": 1 }))?;
    wait_for(path, Duration::from_secs(10))
}

fn ball_y(mcp: &mut Mcp) -> Result<f64> {
    mcp.tool("entity_get", &json!({ "entity": "Ball" }))?["components"]["Transform"]["translation"]
        ["y"]
        .as_f64()
        .context("Ball y")
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "tiles", "-p", "engine_mcp"],
    )?;
    let out = out.join("m20");
    let _ = std::fs::remove_dir_all(&out);
    let info = out.join("remote.json");
    let game = Command::new(exe(root, "tiles"))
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
        .context("tiles 실행 실패")?;
    let mut game = KillOnDrop(game);
    wait_for(&info, Duration::from_secs(30))?;
    let mut mcp = connect(root, &info, "xtask-m20")?;
    mcp.tool("time_pause", &json!({}))?;

    let map = mcp.tool(
        "tilemap_get",
        &json!({ "entity": "Level", "layer": "ground", "y": 8, "h": 3 }),
    )?;
    if map["rows"][0] != "#.......====.......#" || map["errors"] != json!([]) {
        bail!("타일맵 내용이 다름: {map}");
    }

    let before = out.join("before.png");
    shot(&mut mcp, &before)?;
    let brick = pixel(&before, cell(0, 7).0, cell(0, 7).1)?;
    let grass = pixel(&before, cell(3, 10).0, cell(3, 10).1 - 18)?;
    let sky = pixel(&before, cell(10, 4).0, cell(10, 4).1)?;
    if brick[0] < 120 || brick[0] <= brick[1] || grass[1] <= grass[0] || grass[1] <= grass[2] {
        bail!("타일 색이 다름: 벽돌 {brick:?}, 풀 {grass:?}");
    }

    mcp.tool(
        "tilemap_fill",
        &json!({ "entity": "Level", "layer": "ground", "x": 10, "y": 4, "w": 1, "h": 1, "tile": "#" }),
    )?;
    let painted = out.join("painted.png");
    shot(&mut mcp, &painted)?;
    let new_brick = pixel(&painted, cell(10, 4).0, cell(10, 4).1)?;
    if new_brick == sky || new_brick[0] <= new_brick[1] {
        bail!("칠한 칸이 화면에 안 보임: {sky:?} → {new_brick:?}");
    }

    mcp.tool("time_step", &json!({ "frames": 120 }))?;
    let resting = ball_y(&mut mcp)?;
    mcp.tool(
        "tilemap_fill",
        &json!({ "entity": "Level", "layer": "ground", "x": 8, "y": 8, "w": 4, "h": 1 }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 120 }))?;
    let fallen = ball_y(&mut mcp)?;
    if !(-33.0..=-31.0).contains(&resting) || !(-65.0..=-63.0).contains(&fallen) {
        bail!("충돌이 타일을 따르지 않음: 발판 위 y {resting:.2}, 지운 뒤 y {fallen:.2}");
    }
    let graph = mcp.tool("render_graph", &json!({}))?;
    let draws = graph["passes"]
        .as_array()
        .and_then(|p| p.iter().find(|p| p["name"] == "main2d"))
        .and_then(|p| p["draws"].as_u64())
        .unwrap_or(0);

    mcp.tool("engine_exit", &json!({}))?;
    let _ = game.0.wait();
    println!(
        "    M20 타일맵 (AI): tilemap_get 줄 글자 → 스크린숏 벽돌 {brick:?}·풀 {grass:?} → tilemap_fill 하늘 칸 {sky:?} → {new_brick:?} → 공 발판 위 y {resting:.1} → 발판 지움 → 바닥 y {fallen:.1} → main2d 그리기 {draws}번 (청크 묶음)"
    );
    Ok(())
}
