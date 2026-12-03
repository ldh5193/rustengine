//! M29 AI 스모크: 9-슬라이스 테두리가 늘어나지 않는지, 2D 조명이 어두운 곳은 어둡게·빛 근처는 밝게 하는지 스크린숏 픽셀로 확인한다.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::json;

use crate::m15_smoke::connect;
use crate::mcp_smoke::{KillOnDrop, Mcp, exe, wait_for};
use crate::path_str;

fn shot(mcp: &mut Mcp, path: &Path) -> Result<(u32, Vec<u8>)> {
    let _ = std::fs::remove_file(path);
    mcp.tool("render_screenshot", &json!({ "path": path_str(path)? }))?;
    mcp.tool("time_step", &json!({ "frames": 1 }))?;
    wait_for(path, Duration::from_secs(10))?;
    crate::m19_smoke::rgba(path)
}

/// 월드 (x, y)의 화면 픽셀 (카메라 원점, 배율 3, 960×540).
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "화면 좌표"
)]
fn pixel(image: &(u32, Vec<u8>), x: f64, y: f64) -> [u8; 3] {
    let (sx, sy) = ((480.0 + x * 3.0) as usize, (270.0 - y * 3.0) as usize);
    let i = (sy * image.0 as usize + sx) * 4;
    [image.1[i], image.1[i + 1], image.1[i + 2]]
}

fn luma(c: [u8; 3]) -> u32 {
    u32::from(c[0]) + u32::from(c[1]) + u32::from(c[2])
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "tiles", "-p", "engine_mcp"],
    )?;
    let out = out.join("m29");
    let _ = std::fs::remove_dir_all(&out);
    let info = out.join("remote.json");
    let game = Command::new(exe(root, "tiles"))
        .args(["--headless", "--offscreen", "--size", "960x540"])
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
    let mut mcp = connect(root, &info, "xtask-m29")?;
    mcp.tool("time_pause", &json!({}))?;
    mcp.tool(
        "entity_spawn",
        &json!({ "name": "Panel", "components": {
            "Transform": { "translation": { "x": 0.0, "y": 60.0, "z": 5.0 } },
            "Sprite": { "image": { "path": "images/panel.png" }, "size": { "x": 120.0, "y": 36.0 },
                        "slice": { "left": 6.0, "right": 6.0, "top": 6.0, "bottom": 6.0 } }
        } }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 30 }))?;
    let day = shot(&mut mcp, &out.join("day.png"))?;
    // 패널: 왼쪽 끝 -60, 위 끝 78. 테두리 6 (늘리지 않음) → 3 안쪽은 테두리, 9 안쪽은 가운데.
    let border = [
        pixel(&day, -57.0, 60.0),
        pixel(&day, 57.0, 60.0),
        pixel(&day, 0.0, 75.0),
    ];
    let inside = [
        pixel(&day, -51.0, 60.0),
        pixel(&day, 51.0, 60.0),
        pixel(&day, 0.0, 69.0),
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
    let night = shot(&mut mcp, &out.join("night.png"))?;
    let graph = mcp.tool("render_graph", &json!({}))?;
    mcp.tool("engine_exit", &json!({}))?;
    let _ = game.0.wait();

    let far = (
        luma(pixel(&day, -150.0, 85.0)),
        luma(pixel(&night, -150.0, 85.0)),
    );
    let near = (
        luma(pixel(&day, bx, by + 10.0)),
        luma(pixel(&night, bx, by + 10.0)),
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
