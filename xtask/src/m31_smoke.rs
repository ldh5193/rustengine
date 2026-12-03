//! M31 AI 스모크: 자동 타일이 이웃에 따라 프레임을 고르고 칠하면 이웃도 바뀌는지, 물 타일이 시간에 따라 도는지 확인한다.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::json;

use crate::m15_smoke::connect;
use crate::mcp_smoke::{KillOnDrop, Mcp, exe, wait_for};
use crate::path_str;

/// 섬 칸 (x, y)의 지금 프레임 (섬 왼쪽 위 = 월드 (80, 88), 칸 16).
fn frame(mcp: &mut Mcp, x: u32, y: u32) -> Result<i64> {
    let at = json!({ "entity": "Island", "x": 80.0 + f64::from(x) * 16.0 + 8.0, "y": 88.0 - f64::from(y) * 16.0 - 8.0 });
    mcp.tool("tilemap_pick", &at)?["tiles"][0]["frame"]
        .as_i64()
        .context("frame")
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "tiles", "-p", "engine_mcp"],
    )?;
    let out = out.join("m31");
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
    let mut mcp = connect(root, &info, "xtask-m31")?;
    mcp.tool("time_pause", &json!({}))?;
    mcp.tool("time_step", &json!({ "frames": 2 }))?;

    let before = [
        frame(&mut mcp, 1, 0)?,
        frame(&mut mcp, 0, 1)?,
        frame(&mut mcp, 2, 1)?,
    ];
    mcp.tool(
        "tilemap_set",
        &json!({ "entity": "Island", "x": 0, "y": 0, "tile": "#" }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 1 }))?;
    let after = [
        frame(&mut mcp, 1, 0)?,
        frame(&mut mcp, 0, 1)?,
        frame(&mut mcp, 0, 0)?,
    ];

    let water0 = frame(&mut mcp, 1, 2)?;
    mcp.tool("time_step", &json!({ "frames": 15 }))?;
    let water1 = frame(&mut mcp, 1, 2)?;
    mcp.tool("time_step", &json!({ "frames": 15 }))?;
    let water2 = frame(&mut mcp, 1, 2)?;
    mcp.tool("engine_exit", &json!({}))?;
    let _ = game.0.wait();

    // 마스크: 위 1, 오른쪽 2, 아래 4, 왼쪽 8.
    let step = |a: i64, b: i64| (b - 16 + 3 - (a - 16)) % 3 == 1;
    if before != [6, 2, 11]
        || after != [14, 3, 6]
        || !(16..=18).contains(&water0)
        || !step(water0, water1)
        || !step(water1, water2)
    {
        bail!(
            "타일 프레임이 어긋남: 처음 {before:?}, 칠한 뒤 {after:?}, 물 {water0} → {water1} → {water2}"
        );
    }
    println!(
        "    M31 타일맵 확장 (AI): 자동 타일 {before:?} → (0,0) 칠하기 → 이웃까지 {after:?} → 물 프레임 {water0} → {water1} → {water2} (4fps, 15틱마다)"
    );
    Ok(())
}
