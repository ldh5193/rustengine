//! M51 AI 스모크: `third_person` 아레나에서 내비메시를 굽고(두 번 = 같은 결과), 계단 위·경사로 위로 길을 찾고, 가파른 경사 위는 길이 없고, NPC가 실제로 걸어 올라가는지 확인한다.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use crate::m15_smoke::connect;
use crate::mcp_smoke::{KillOnDrop, Mcp, exe, wait_for};
use crate::path_str;

fn walk(mcp: &mut Mcp, to: [f64; 3]) -> Result<(Value, Value)> {
    mcp.tool("nav3d_move", &json!({ "entity": "Guide", "to": to }))?;
    let mut status = Value::Null;
    for _ in 0..20 {
        mcp.tool("time_step", &json!({ "frames": 60 }))?;
        status = mcp.tool("nav3d_status", &json!({ "entity": "Guide" }))?;
        if status["status"] != json!("moving") {
            break;
        }
    }
    let body = mcp.tool("physics3d_character", &json!({ "entity": "Guide" }))?;
    Ok((status, body))
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "third_person", "-p", "engine_mcp"],
    )?;
    let out = out.join("m51");
    let _ = std::fs::remove_dir_all(&out);
    let info = out.join("remote.json");
    let game = Command::new(exe(root, "third_person"))
        .args(["--headless", "--offscreen", "--size", "960x540"])
        .args(["--remote", "0", "--remote-info", path_str(&info)?])
        .args(["--log-dir", path_str(&out.join("logs"))?])
        .args(["--journal-dir", path_str(&out.join("journal"))?])
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("third_person 실행 실패")?;
    let mut game = KillOnDrop(game);
    wait_for(&info, Duration::from_secs(60))?;
    let mut mcp = connect(root, &info, "xtask-m51")?;
    mcp.tool("time_pause", &json!({}))?;
    mcp.tool("time_step", &json!({ "frames": 5 }))?;
    let first = mcp.tool("nav3d_bake", &json!({}))?["navmeshes"][0].clone();
    let second = mcp.tool("nav3d_bake", &json!({}))?["navmeshes"][0].clone();
    let stairs = mcp.tool(
        "nav3d_path",
        &json!({ "from": [-10.0, 0.0, 14.0], "to": [0.0, 1.6, -6.5] }),
    )?;
    let steep = mcp.tool(
        "nav3d_path",
        &json!({ "from": [-10.0, 0.0, 14.0], "to": [-6.0, 3.0, -2.5] }),
    )?;
    let (up_stairs, body_stairs) = walk(&mut mcp, [0.0, 1.6, -6.5])?;
    let (up_ramp, body_ramp) = walk(&mut mcp, [6.0, 2.0, -7.8])?;
    mcp.tool("engine_exit", &json!({}))?;
    let _ = game.0.wait();
    let y = |v: &Value| v["position"][1].as_f64().unwrap_or(f64::NAN);
    let last_y = stairs["points"]
        .as_array()
        .and_then(|p| p.last())
        .map_or(f64::NAN, |p| p[1].as_f64().unwrap_or(f64::NAN));
    if first["walkable"].as_u64().unwrap_or(0) < 5_000
        || first["walkable"] != second["walkable"]
        || first["spans"] != second["spans"]
        || stairs["found"] != json!(true)
        || (last_y - 1.6).abs() > 0.05
        || steep["found"] != json!(false)
        || up_stairs["status"] != json!("arrived")
        || (y(&body_stairs) - 1.6).abs() > 0.1
        || up_ramp["status"] != json!("arrived")
        || (y(&body_ramp) - 2.0).abs() > 0.1
    {
        bail!(
            "내비메시가 어긋남:\n 굽기 {first} / {second}\n 계단 길 {stairs}\n 가파른 곳 {steep}\n 계단 걷기 {up_stairs} {body_stairs}\n 경사로 걷기 {up_ramp} {body_ramp}"
        );
    }
    println!(
        "    M51 3D 내비메시 (AI, third_person 아레나 40 m): 굽기 걸을 수 있는 칸 {} ({} ms, 두 번 같음) → nav3d_path 계단 위 점 {}개·{} m, 가파른 경사(56°) 위 = 길 없음 → Guide가 걸어서 계단 위 y {:.2} 도착 → 경사로 위 y {:.2} 도착",
        first["walkable"],
        first["ms"],
        stairs["points"].as_array().map_or(0, Vec::len),
        stairs["length"],
        y(&body_stairs),
        y(&body_ramp)
    );
    Ok(())
}
