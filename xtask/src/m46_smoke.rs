//! M46 AI 스모크: `third_person`에서 합성 입력으로 계단·경사로·점프·움직이는 발판을 지나고, 카메라 당김·목표 센서·관절·볼록 껍질 상자를 숫자로 확인한다.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use crate::m15_smoke::connect;
use crate::mcp_smoke::{KillOnDrop, Mcp, exe, wait_for};
use crate::path_str;

fn character(mcp: &mut Mcp) -> Result<Value> {
    mcp.tool("physics3d_character", &json!({ "entity": "Player" }))
}

fn pos(v: &Value, axis: usize) -> f64 {
    v["position"][axis].as_f64().unwrap_or_default()
}

fn put(mcp: &mut Mcp, x: f64, y: f64, z: f64) -> Result<()> {
    mcp.tool(
        "component_set",
        &json!({ "entity": "Player", "component": "Transform", "value": { "translation": { "x": x, "y": y, "z": z } } }),
    )?;
    Ok(())
}

fn hold(mcp: &mut Mcp, key: &str, frames: u32) -> Result<()> {
    mcp.tool("input_key", &json!({ "key": key, "mode": "Press" }))?;
    mcp.tool("time_step", &json!({ "frames": frames }))?;
    mcp.tool("input_key", &json!({ "key": key, "mode": "Release" }))?;
    mcp.tool("time_step", &json!({ "frames": 1 }))?;
    Ok(())
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "third_person", "-p", "engine_mcp"],
    )?;
    let out = out.join("m46");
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
    wait_for(&info, Duration::from_secs(30))?;
    let mut mcp = connect(root, &info, "xtask-m46")?;
    mcp.tool("time_pause", &json!({}))?;
    mcp.tool("time_step", &json!({ "frames": 10 }))?;
    let camera = mcp.tool("camera3d_status", &json!({}))?;
    hold(&mut mcp, "W", 240)?;
    let stairs = character(&mut mcp)?;
    put(&mut mcp, 6.0, 0.05, 2.0)?;
    hold(&mut mcp, "W", 200)?;
    let ramp = character(&mut mcp)?;
    let goal =
        mcp.tool("entity_get", &json!({ "entity": "Goal" }))?["components"]["GoalZone"]["reached"]
            .clone();
    let floor = pos(&ramp, 1);
    mcp.tool("input_key", &json!({ "key": "Space", "mode": "Press" }))?;
    let mut peak = floor;
    for _ in 0..12 {
        mcp.tool("time_step", &json!({ "frames": 3 }))?;
        peak = peak.max(pos(&character(&mut mcp)?, 1));
    }
    mcp.tool("input_key", &json!({ "key": "Space", "mode": "Release" }))?;
    let (rest, crate_y, joints) = rest_checks(&mut mcp)?;
    mcp.tool("engine_exit", &json!({}))?;
    let _ = game.0.wait();
    let ride = (
        pos(&rest.1, 0) - pos(&rest.0, 0),
        rest.1["ground_name"].clone(),
    );
    let gaps: Vec<f64> = joints["joints"].as_array().map_or_else(Vec::new, |j| {
        j.iter().map(|x| x["gap"].as_f64().unwrap_or(9.0)).collect()
    });
    if camera["blocked"] != json!(true)
        || camera["actual_distance"].as_f64().unwrap_or(9.0) >= 4.0
        || pos(&stairs, 1) < 1.5
        || (floor - 2.0).abs() > 0.1
        || goal != json!(1)
        || peak - floor < 0.7
        || ride.0 < 1.0
        || ride.1 != json!("Platform")
        || !(0.2..1.0).contains(&crate_y)
        || gaps.len() != 2
        || gaps.first().is_none_or(|g| *g > 0.05)
        || gaps.get(1).is_none_or(|g| *g > 2.55)
    {
        bail!(
            "3D 캐릭터가 어긋남: 카메라 {camera}\n 계단 {stairs}\n 경사 {ramp}\n 목표 {goal}, 점프 최고 {peak:.2} (바닥 {floor:.2}), 발판 {ride:?}, 상자 y {crate_y:.2}, 관절 {joints}"
        );
    }
    println!(
        "    M46 3D 캐릭터 (AI, third_person): 카메라 벽에 막혀 5 → {:.2} m → W 4초: 계단 위 {:.2} m → 경사로 위 {floor:.2} m, 목표 센서 1회 → 점프 +{:.2} m → 발판 2초에 {:.2} m 함께 이동 → 볼록 껍질 상자 y {crate_y:.2}, 관절 2개 (경첩·밧줄 간격 {:?})",
        camera["actual_distance"].as_f64().unwrap_or_default(),
        pos(&stairs, 1),
        peak - floor,
        ride.0,
        gaps.iter()
            .map(|g| (g * 100.0).round() / 100.0)
            .collect::<Vec<_>>()
    );
    Ok(())
}

/// 발판 타기 (전, 후), 상자 높이, 관절 목록.
fn rest_checks(mcp: &mut Mcp) -> Result<((Value, Value), f64, Value)> {
    let platform = mcp.tool("entity_get", &json!({ "entity": "Platform" }))?["components"]["Transform"]["translation"].clone();
    let px = platform["x"].as_f64().unwrap_or_default();
    put(mcp, px, 0.8, 4.0)?;
    mcp.tool("time_step", &json!({ "frames": 10 }))?;
    let before = character(mcp)?;
    mcp.tool("time_step", &json!({ "frames": 120 }))?;
    let after = character(mcp)?;
    let crate_y = mcp.tool("entity_get", &json!({ "entity": "CrateA" }))?["components"]["Transform"]["translation"]["y"]
        .as_f64()
        .unwrap_or_default();
    let joints = mcp.tool("physics3d_joints", &json!({}))?;
    Ok(((before, after), crate_y, joints))
}
