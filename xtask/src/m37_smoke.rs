//! M37 AI 스모크: `physics_sandbox` Hero가 합성 입력으로 한쪽 발판에서 아래+점프로 내려가고, 계단을 걸어 오르고, 점프 키를 일찍 떼면 낮게 뛰는지 확인한다.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value as Json, json};

use crate::m15_smoke::connect;
use crate::mcp_smoke::{KillOnDrop, Mcp, exe, wait_for};
use crate::path_str;

const FLOOR_Y: f64 = -300.0;

fn hero(mcp: &mut Mcp) -> Result<Json> {
    mcp.tool("physics_character", &json!({ "entity": "Hero" }))
}

fn y(v: &Json) -> f64 {
    v["position"][1].as_f64().unwrap_or_default()
}

/// 점프 키를 `frames`틱 누르고 뗀 뒤 가장 높이 올라간 y.
fn jump_peak(mcp: &mut Mcp, frames: u32) -> Result<f64> {
    mcp.tool("input_key", &json!({ "key": "W", "mode": "Press" }))?;
    mcp.tool("time_step", &json!({ "frames": frames }))?;
    mcp.tool("input_key", &json!({ "key": "W", "mode": "Release" }))?;
    let mut peak = f64::MIN;
    for _ in 0..40 {
        mcp.tool("time_step", &json!({ "frames": 2 }))?;
        peak = peak.max(y(&hero(mcp)?));
    }
    Ok(peak)
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &[
            "build",
            "--quiet",
            "-p",
            "physics_sandbox",
            "-p",
            "engine_mcp",
        ],
    )?;
    let out = out.join("m37");
    let _ = std::fs::remove_dir_all(&out);
    let info = out.join("remote.json");
    let game = Command::new(exe(root, "physics_sandbox"))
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
        .context("physics_sandbox 실행 실패")?;
    let mut game = KillOnDrop(game);
    wait_for(&info, Duration::from_secs(30))?;
    let mut mcp = connect(root, &info, "xtask-m37")?;
    mcp.tool("time_pause", &json!({}))?;
    mcp.tool("time_step", &json!({ "frames": 10 }))?;
    let floor = y(&hero(&mut mcp)?);
    let short = jump_peak(&mut mcp, 2)? - floor;
    let long = jump_peak(&mut mcp, 30)? - floor;
    let on_ledge = hero(&mut mcp)?;

    mcp.tool("input_key", &json!({ "key": "S", "mode": "Press" }))?;
    mcp.tool("input_key", &json!({ "key": "W" }))?;
    mcp.tool("time_step", &json!({ "frames": 3 }))?;
    mcp.tool("input_key", &json!({ "key": "S", "mode": "Release" }))?;
    mcp.tool("time_step", &json!({ "frames": 50 }))?;
    let dropped = hero(&mut mcp)?;

    mcp.tool(
        "component_set",
        &json!({ "entity": "Hero", "component": "Transform", "value": { "translation": { "x": -440.0, "y": FLOOR_Y + 12.0 } } }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 5 }))?;
    mcp.tool("input_key", &json!({ "key": "A", "mode": "Press" }))?;
    mcp.tool("time_step", &json!({ "frames": 60 }))?;
    mcp.tool("input_key", &json!({ "key": "A", "mode": "Release" }))?;
    let stairs = hero(&mut mcp)?;
    mcp.tool("engine_exit", &json!({}))?;
    let _ = game.0.wait();

    if short > long * 0.5
        || on_ledge["ground"] != "Ledge"
        || dropped["ground"] != "Floor"
        || (y(&dropped) - floor).abs() > 0.5
        || stairs["ground"] != "Step2"
        || (y(&stairs) - (FLOOR_Y + 18.0 + 12.0)).abs() > 0.5
    {
        bail!(
            "조작감이 어긋남: 짧은 점프 {short:.1} / 긴 점프 {long:.1}\n  발판 {on_ledge}\n  내려감 {dropped}\n  계단 {stairs}"
        );
    }
    println!(
        "    M37 조작감 (AI, physics_sandbox): W 2틱 → 높이 {short:.1}, 30틱 → {long:.1} (일찍 떼면 낮게) → Ledge 위 → S+W → 아래 Floor y {:.1} → A로 계단 6·12·18 → Step2 위 y {:.1}",
        y(&dropped),
        y(&stairs)
    );
    Ok(())
}
