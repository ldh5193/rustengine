//! M25 AI 스모크: 합성 게임패드 입력으로 dodge 우주선이 스틱 세기만큼 움직이는지 확인한다.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::json;

use crate::m15_smoke::connect;
use crate::mcp_smoke::{KillOnDrop, Mcp, exe, wait_for};
use crate::path_str;

fn player_x(mcp: &mut Mcp) -> Result<f64> {
    mcp.tool("entity_get", &json!({ "entity": "Player" }))?["components"]["Transform"]
        ["translation"]["x"]
        .as_f64()
        .context("Player x")
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "dodge", "-p", "engine_mcp"],
    )?;
    let out = out.join("m25");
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
    let mut mcp = connect(root, &info, "xtask-m25")?;
    mcp.tool("time_pause", &json!({}))?;

    let x0 = player_x(&mut mcp)?;
    mcp.tool(
        "input_gamepad",
        &json!({ "axis": "LeftStickX", "value": 0.6 }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 60 }))?;
    let state = mcp.tool("input_state", &json!({}))?;
    let analog = state["action_values"]["right"].as_f64().unwrap_or_default();
    let x1 = player_x(&mut mcp)?;

    mcp.tool(
        "input_gamepad",
        &json!({ "axis": "LeftStickX", "value": 0.0 }),
    )?;
    mcp.tool(
        "input_gamepad",
        &json!({ "button": "DPadLeft", "mode": "Press" }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 30 }))?;
    let x2 = player_x(&mut mcp)?;
    mcp.tool(
        "input_gamepad",
        &json!({ "button": "DPadLeft", "mode": "Release" }),
    )?;

    let half = x1 - x0;
    let full = x1 - x2;
    // 스틱 0.6 → 데드존 0.2 뒤 세기 0.5 → 1초에 속도 90의 절반, 십자 = 세기 1로 0.5초.
    if (half - 45.0).abs() > 1.5 || (full - 45.0).abs() > 1.5 || (analog - 0.5).abs() > 0.01 {
        bail!("패드 이동이 어긋남: 스틱 {half:.2}, 십자 {full:.2}, 세기 {analog:.3}");
    }
    mcp.tool("engine_exit", &json!({}))?;
    let _ = game.0.wait();
    println!(
        "    M25 게임패드 (AI): 스틱 0.6 → 세기 {analog:.2}, 60틱 {half:.1}px → 십자 왼쪽 30틱 {full:.1}px"
    );
    Ok(())
}
