//! M27 AI 스모크: 샌드박스 캐릭터가 합성 입력으로 한쪽 발판을 뚫고 올라서고, 걸어 내려가 경사를 오르는지 확인한다.

use std::path::Path;

use anyhow::{Result, bail};
use serde_json::{Value as Json, json};

use crate::mcp_smoke::Mcp;
use crate::smoke_util::launch;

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
    let (mut game, mut mcp) = launch(root, &out, "physics_sandbox", "xtask-m27", &["--headless"])?;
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
