//! M30 AI 스모크: dodge 우주선 상태 머신을 입력·명령·Luau로 움직여 상태 전이를 확인한다.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value as Json, json};

use crate::m15_smoke::connect;
use crate::mcp_smoke::{KillOnDrop, Mcp, exe, wait_for};
use crate::path_str;

fn machine(mcp: &mut Mcp) -> Result<Json> {
    Ok(mcp.tool("anim_status", &json!({ "entity": "Player" }))?["machine"].clone())
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "dodge", "-p", "engine_mcp"],
    )?;
    let out = out.join("m30");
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
    let mut mcp = connect(root, &info, "xtask-m30")?;
    mcp.tool("time_pause", &json!({}))?;
    mcp.tool("time_step", &json!({ "frames": 2 }))?;
    let mut seen = vec![machine(&mut mcp)?["state"].clone()];

    mcp.tool("input_key", &json!({ "key": "W", "mode": "Press" }))?;
    mcp.tool("time_step", &json!({ "frames": 3 }))?;
    seen.push(machine(&mut mcp)?["state"].clone());
    mcp.tool("input_key", &json!({ "key": "W", "mode": "Release" }))?;
    mcp.tool("time_step", &json!({ "frames": 3 }))?;
    seen.push(machine(&mut mcp)?["state"].clone());

    mcp.tool(
        "script_eval",
        &json!({ "code": "anim.trigger(world.find('Player'), 'hit')" }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 1 }))?;
    let hit = machine(&mut mcp)?;
    seen.push(hit["state"].clone());
    mcp.tool("time_step", &json!({ "frames": 20 }))?;
    seen.push(machine(&mut mcp)?["state"].clone());

    mcp.tool(
        "input_gamepad",
        &json!({ "axis": "LeftStickY", "value": 0.5 }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 2 }))?;
    let slow = mcp.tool("anim_status", &json!({ "entity": "Player" }))?;
    seen.push(slow["machine"]["state"].clone());
    mcp.tool("engine_exit", &json!({}))?;
    let _ = game.0.wait();

    let expected = json!(["idle", "thrust", "idle", "hit", "idle", "thrust"]);
    if Json::Array(seen.clone()) != expected
        || hit["last_transition"] != json!(["idle", "hit"])
        || (slow["machine"]["params"]["speed"]
            .as_f64()
            .unwrap_or_default()
            - 0.375)
            .abs()
            > 1e-3
    {
        bail!("상태 전이가 어긋남: {seen:?}, hit {hit}, 마지막 {slow}");
    }
    println!(
        "    M30 상태 머신 (AI): idle → W(speed 1) thrust → 뗌 idle → Luau anim.trigger hit → 20틱 뒤 클립 끝 idle → 패드 스틱 0.5 → speed 0.375 thrust (재생 속도 0.375배)"
    );
    Ok(())
}
