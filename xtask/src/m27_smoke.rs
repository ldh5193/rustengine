//! M27 AI 스모크: 샌드박스 캐릭터가 합성 입력으로 한쪽 발판을 뚫고 올라서고, 걸어 내려가 경사를 오르는지 확인한다.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value as Json, json};

use crate::m15_smoke::connect;
use crate::mcp_smoke::{KillOnDrop, Mcp, exe, wait_for};
use crate::path_str;

fn hero(mcp: &mut Mcp) -> Result<Json> {
    mcp.tool("physics_character", &json!({ "entity": "Hero" }))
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
    let out = out.join("m27");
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
    let mut mcp = connect(root, &info, "xtask-m27")?;
    mcp.tool("time_pause", &json!({}))?;
    mcp.tool("time_step", &json!({ "frames": 10 }))?;
    let start = hero(&mut mcp)?;

    mcp.tool(
        "input_gamepad",
        &json!({ "button": "South", "mode": "Press" }),
    )?;
    let mut peak = f64::MIN;
    for i in 0..30 {
        if i == 15 {
            mcp.tool(
                "input_gamepad",
                &json!({ "button": "South", "mode": "Release" }),
            )?;
        }
        mcp.tool("time_step", &json!({ "frames": 2 }))?;
        peak = peak.max(hero(&mut mcp)?["position"][1].as_f64().unwrap_or_default());
    }
    let ledge = hero(&mut mcp)?;

    mcp.tool("input_key", &json!({ "key": "D", "mode": "Press" }))?;
    mcp.tool("time_step", &json!({ "frames": 90 }))?;
    let ramp = hero(&mut mcp)?;
    mcp.tool("input_key", &json!({ "key": "D", "mode": "Release" }))?;
    mcp.tool("engine_exit", &json!({}))?;
    let _ = game.0.wait();

    let y = |v: &Json| v["position"][1].as_f64().unwrap_or_default();
    let slope = ramp["slope_degrees"].as_f64().unwrap_or_default();
    if start["grounded"] != true
        || ledge["ground"] != "Ledge"
        || ledge["grounded"] != true
        || ramp["ground"] != "Ramp"
        || (slope - 20.05).abs() > 1.0
        || y(&ramp) <= y(&ledge)
    {
        bail!("캐릭터 이동이 어긋남:\n  시작 {start}\n  발판 {ledge}\n  경사 {ramp}");
    }
    println!(
        "    M27 캐릭터 (AI): 바닥 y {:.1} → 패드 South 점프 (최고 {peak:.1}) → 한쪽 발판 Ledge 위 y {:.1} → D 90틱 → Ramp 위 y {:.1}, 경사 {slope:.1}°",
        y(&start),
        y(&ledge),
        y(&ramp)
    );
    Ok(())
}
