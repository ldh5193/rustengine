//! M29 AI 스모크: 9-슬라이스 테두리가 늘어나지 않는지, 2D 조명이 어두운 곳은 어둡게·빛 근처는 밝게 하는지 스크린숏 픽셀로 확인한다.

use std::path::Path;

use crate::smoke_util::{launch, luma, shot, world_pixel};
use anyhow::{Result, bail};
use serde_json::json;

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "tiles", "-p", "engine_mcp"],
    )?;
    let out = out.join("m29");
    let _ = std::fs::remove_dir_all(&out);
    let (mut game, mut mcp) = launch(
        root,
        &out,
        "tiles",
        "xtask-m29",
        &["--headless", "--offscreen", "--size", "960x540"],
    )?;
    mcp.tool(
        "entity_spawn",
        &json!({ "name": "Panel", "components": {
            "Transform": { "translation": { "x": 0.0, "y": 60.0, "z": 5.0 } },
            "Sprite": { "image": { "path": "images/panel.png" }, "size": { "x": 120.0, "y": 36.0 },
                        "slice": { "left": 6.0, "right": 6.0, "top": 6.0, "bottom": 6.0 } }
        } }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 30 }))?;
    let day = shot(&mut mcp, &out.join("day.png"), 1)?;
    // 패널: 왼쪽 끝 -60, 위 끝 78. 테두리 6 (늘리지 않음) → 3 안쪽은 테두리, 9 안쪽은 가운데.
    let border = [
        world_pixel(&day, -57.0, 60.0),
        world_pixel(&day, 57.0, 60.0),
        world_pixel(&day, 0.0, 75.0),
    ];
    let inside = [
        world_pixel(&day, -51.0, 60.0),
        world_pixel(&day, 51.0, 60.0),
        world_pixel(&day, 0.0, 69.0),
    ];
    let light = |c: [u8; 3]| c.iter().all(|&v| v > 180);
    let blue = |c: [u8; 3]| c[2] > 100 && c[0] < 80;
    if !border.iter().all(|&c| light(c)) || !inside.iter().all(|&c| blue(c)) {
        bail!("9-슬라이스가 어긋남: 테두리 {border:?}, 안쪽 {inside:?}");
    }

    let ball = mcp.tool("entity_get", &json!({ "entity": "Ball" }))?["components"]["Transform"]
        ["translation"]
        .clone();
    let (bx, by) = (
        ball["x"].as_f64().unwrap_or_default(),
        ball["y"].as_f64().unwrap_or_default(),
    );
    mcp.tool("input_key", &json!({ "key": "L" }))?;
    mcp.tool("time_step", &json!({ "frames": 2 }))?;
    let night = shot(&mut mcp, &out.join("night.png"), 1)?;
    let graph = mcp.tool("render_graph", &json!({}))?;
    mcp.tool("engine_exit", &json!({}))?;
    let _ = game.0.wait();

    let far = (
        luma(&world_pixel(&day, -150.0, 85.0)),
        luma(&world_pixel(&night, -150.0, 85.0)),
    );
    let near = (
        luma(&world_pixel(&day, bx, by + 10.0)),
        luma(&world_pixel(&night, bx, by + 10.0)),
    );
    let passes = graph.to_string();
    if far.1 * 2 > far.0 || near.1 <= far.1 * 3 || !passes.contains("light2d_apply") {
        bail!("2D 조명이 어긋남: 먼 곳 {far:?}, 공 위 {near:?}, 그래프 {passes}");
    }
    println!(
        "    M29 스프라이트 그리기 (AI): 9-슬라이스 120×36 테두리 6 유지 (테두리 {:?}, 안쪽 {:?}) → L 밤: 먼 곳 밝기 {} → {}, 공 위 {} → {} (빛), 렌더 그래프 lights2d·light2d_apply",
        border[0], inside[0], far.0, far.1, near.0, near.1
    );
    Ok(())
}
