//! M20 AI 스모크: MCP로 타일을 읽고 칠하고, 스크린숏 픽셀과 공의 위치로 그림·충돌이 따라오는지 확인한다.

use std::path::Path;

use anyhow::{Context, Result, bail};
use serde_json::json;

use crate::m3_smoke::pixel;
use crate::mcp_smoke::Mcp;
use crate::smoke_util::{SCREEN_SIZE, SCREEN_ZOOM, launch, screen, shot_file};

/// 칸 (x, y)의 가운데 화면 좌표 (맵 왼쪽 위 = 월드 (-160, 90), 칸 16).
fn cell(x: u32, y: u32) -> (u32, u32) {
    screen(
        SCREEN_SIZE,
        SCREEN_ZOOM,
        -160.0 + f64::from(x) * 16.0 + 8.0,
        90.0 - f64::from(y) * 16.0 - 8.0,
    )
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
    let (mut game, mut mcp) = launch(
        root,
        &out,
        "tiles",
        "xtask-m20",
        &["--headless", "--offscreen", "--size", "960x540"],
    )?;

    let map = mcp.tool(
        "tilemap_get",
        &json!({ "entity": "Level", "layer": "ground", "y": 8, "h": 3 }),
    )?;
    if map["rows"][0] != "#.......====.......#" || map["errors"] != json!([]) {
        bail!("타일맵 내용이 다름: {map}");
    }

    let before = out.join("before.png");
    shot_file(&mut mcp, &before, 1)?;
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
    shot_file(&mut mcp, &painted, 1)?;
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
