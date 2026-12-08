//! M25 AI 스모크: 합성 게임패드 입력으로 dodge 우주선이 스틱 세기만큼 움직이는지 확인한다.

use std::path::Path;

use anyhow::{Context, Result, bail};
use serde_json::json;

use crate::mcp_smoke::Mcp;
use crate::smoke_util::launch;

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
    let (mut game, mut mcp) = launch(root, &out, "dodge", "xtask-m25", &["--headless"])?;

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
