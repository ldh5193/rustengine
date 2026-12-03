//! M28 AI 스모크: 명령·Luau로 트윈을 걸고 프레임별 값이 곡선을 따르는지, 끝나면 멈추는지 확인한다.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::json;

use crate::m15_smoke::connect;
use crate::mcp_smoke::{KillOnDrop, Mcp, exe, wait_for};
use crate::path_str;

fn coin_y(mcp: &mut Mcp) -> Result<f64> {
    mcp.tool("entity_get", &json!({ "entity": "coin_1" }))?["components"]["Transform"]
        ["translation"]["y"]
        .as_f64()
        .context("coin_1 y")
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "dodge", "-p", "engine_mcp"],
    )?;
    let out = out.join("m28");
    let _ = std::fs::remove_dir_all(&out);
    let info = out.join("remote.json");
    let game = Command::new(exe(root, "dodge"))
        .args([
            "--headless",
            "--remote",
            "0",
            "--remote-info",
            path_str(&info)?,
        ])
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
    let mut mcp = connect(root, &info, "xtask-m28")?;
    mcp.tool("time_pause", &json!({}))?;

    let y0 = coin_y(&mut mcp)?;
    mcp.tool(
        "tween_play",
        &json!({ "entity": "coin_1", "path": "Transform.translation.y", "to": [20.0],
                 "relative": true, "duration": 0.5, "ease": "InQuad", "name": "lift" }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 15 }))?;
    let half = coin_y(&mut mcp)? - y0;
    let status = mcp.tool("tween_status", &json!({ "entity": "coin_1" }))?;
    let progress = status["tracks"][0]["progress"].as_f64().unwrap_or_default();
    mcp.tool("time_step", &json!({ "frames": 30 }))?;
    let end = coin_y(&mut mcp)? - y0;
    let finished =
        mcp.tool("tween_status", &json!({ "entity": "coin_1" }))?["tracks"][0]["finished"] == true;

    mcp.tool(
        "script_eval",
        &json!({ "code": "tween.to(world.find('Player'), 'Transform.scale', {2, 2, 1}, 0.25, 'Linear', 'grow')" }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 8 }))?;
    let mid =
        mcp.tool("entity_get", &json!({ "entity": "Player" }))?["components"]["Transform"]["scale"]
            ["x"]
            .as_f64()
            .unwrap_or_default();
    mcp.tool("time_step", &json!({ "frames": 10 }))?;
    let grown = mcp.tool("entity_get", &json!({ "entity": "Player" }))?["components"]["Transform"]
        ["scale"]["x"]
        .as_f64()
        .unwrap_or_default();

    mcp.tool("engine_exit", &json!({}))?;
    let _ = game.0.wait();
    // InQuad 절반 = 0.25 → 20 × 0.25 = 5.
    if (half - 5.0).abs() > 0.05
        || (progress - 0.5).abs() > 0.01
        || (end - 20.0).abs() > 1e-3
        || !finished
        || (mid - 1.0 - 8.0 / 15.0).abs() > 0.02
        || (grown - 2.0).abs() > 1e-4
    {
        bail!(
            "트윈 값이 어긋남: 절반 {half:.3} (진행 {progress:.3}), 끝 {end:.3} (끝남 {finished}), Luau 크기 {mid:.3} → {grown:.3}"
        );
    }
    println!(
        "    M28 트윈 (AI): tween_play InQuad +20 → 15틱 {half:.2} (진행 {progress:.2}) → 45틱 {end:.2}·끝남 → Luau tween.to 크기 8틱 {mid:.3} → {grown:.2}"
    );
    Ok(())
}
