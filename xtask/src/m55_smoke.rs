//! M55 AI 스모크: shrine 1D 블렌드 트리(걷기·달리기 가중치·위상), `third_person` 계단 가장자리에서 발 IK(땅 높이·골반 내림·끝점 오차, 끄면 골반 원래대로)를 확인한다.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use crate::m15_smoke::connect;
use crate::mcp_smoke::{KillOnDrop, Mcp, exe, wait_for};
use crate::path_str;

fn launch(root: &Path, out: &Path, game: &str) -> Result<(KillOnDrop, Mcp)> {
    let info = out.join(format!("{game}.json"));
    let child = Command::new(exe(root, game))
        .args(["--headless", "--offscreen", "--size", "640x360"])
        .args(["--remote", "0", "--remote-info", path_str(&info)?])
        .args(["--log-dir", path_str(&out.join("logs"))?])
        .args(["--journal-dir", path_str(&out.join("journal"))?])
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("{game} 실행 실패"))?;
    let child = KillOnDrop(child);
    wait_for(&info, Duration::from_secs(60))?;
    let mut mcp = connect(root, &info, "xtask-m55")?;
    mcp.tool("time_pause", &json!({}))?;
    mcp.tool("time_step", &json!({ "frames": 10 }))?;
    Ok((child, mcp))
}

fn weight(status: &Value, clip: &str) -> f64 {
    status["blend"]
        .as_array()
        .and_then(|b| b.iter().find(|w| w["clip"] == json!(clip)))
        .and_then(|w| w["weight"].as_f64())
        .unwrap_or(0.0)
}

fn set(mcp: &mut Mcp, entity: &str, component: &str, path: &str, value: Value) -> Result<()> {
    mcp.tool(
        "component_set",
        &json!({ "entity": entity, "component": component, "path": path, "value": value }),
    )?;
    Ok(())
}

fn hips_y(mcp: &mut Mcp) -> Result<f64> {
    let s = mcp.tool(
        "anim3d_status",
        &json!({ "entity": "PlayerModel", "bone": "Hips" }),
    )?;
    Ok(s["bone"][1].as_f64().unwrap_or(f64::NAN))
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &[
            "build",
            "--quiet",
            "-p",
            "shrine",
            "-p",
            "third_person",
            "-p",
            "engine_mcp",
        ],
    )?;
    let out = out.join("m55");
    let _ = std::fs::remove_dir_all(&out);

    let (mut shrine, mut mcp) = launch(root, &out, "shrine")?;
    let idle = mcp.tool("anim3d_status", &json!({ "entity": "PlayerModel" }))?;
    mcp.tool("input_key", &json!({ "key": "W", "mode": "Press" }))?;
    mcp.tool("time_step", &json!({ "frames": 40 }))?;
    let walk = mcp.tool("anim3d_status", &json!({ "entity": "PlayerModel" }))?;
    mcp.tool("input_key", &json!({ "key": "ShiftLeft", "mode": "Press" }))?;
    mcp.tool("time_step", &json!({ "frames": 40 }))?;
    let run = mcp.tool("anim3d_status", &json!({ "entity": "PlayerModel" }))?;
    mcp.tool("engine_exit", &json!({}))?;
    let _ = shrine.0.wait();
    let phase = run["time"].as_f64().unwrap_or(f64::NAN);
    if idle["state"] != json!("move")
        || weight(&idle, "Idle") < 0.99
        || weight(&walk, "Walk") < 0.99
        || weight(&run, "Run") < 0.99
        || run["clip"] != json!("@move")
        || !(0.0..1.0).contains(&phase)
    {
        bail!("M55 블렌드 어긋남: 멈춤 {idle}\n 걷기 {walk}\n 달리기 {run}");
    }

    let (mut game, mut mcp) = launch(root, &out, "third_person")?;
    // 계단 한 칸(0.2 m) 가장자리에 옆으로: 두 발이 0.6 m 칸과 0.4 m 칸에
    set(
        &mut mcp,
        "Player",
        "Transform",
        "translation",
        json!({ "x": 0.0, "y": 0.7, "z": -1.08 }),
    )?;
    set(
        &mut mcp,
        "Player",
        "Transform",
        "rotation",
        json!({ "x": 0.0, "y": std::f64::consts::FRAC_1_SQRT_2, "z": 0.0, "w": std::f64::consts::FRAC_1_SQRT_2 }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 40 }))?;
    let ik = mcp.tool("anim3d_ik", &json!({ "entity": "PlayerModel" }))?;
    let on = hips_y(&mut mcp)?;
    set(&mut mcp, "PlayerModel", "FootIk3d", "weight", json!(0.0))?;
    mcp.tool("time_step", &json!({ "frames": 2 }))?;
    let off = hips_y(&mut mcp)?;
    mcp.tool("engine_exit", &json!({}))?;
    let _ = game.0.wait();
    let foot = &ik["foot"];
    let num = |v: &Value| v.as_f64().unwrap_or(f64::NAN);
    let ground: Vec<f64> = foot["ground"]
        .as_array()
        .map_or_else(Vec::new, |g| g.iter().map(num).collect());
    let errors: Vec<f64> = foot["error"]
        .as_array()
        .map_or_else(Vec::new, |g| g.iter().map(num).collect());
    let drop = num(&foot["drop"]);
    let step = ground.iter().copied().fold(f64::NEG_INFINITY, f64::max)
        - ground.iter().copied().fold(f64::INFINITY, f64::min);
    if ground.len() != 2
        || (step - 0.2).abs() > 0.02
        || (drop + 0.2).abs() > 0.03
        || errors.iter().any(|e| e.is_nan() || *e >= 0.01)
        || (off - on - 0.2).abs() > 0.03
    {
        bail!("M55 발 IK 어긋남: {ik}, 골반 켬 {on:.3} / 끔 {off:.3}");
    }
    println!(
        "    M55 3D 애니메이션 (AI): shrine 블렌드 상태 move — 멈춤 Idle 1.0 → W 걷기 Walk {:.2} → Shift 달리기 Run {:.2} (위상 {phase:.2}) → third_person 계단 가장자리: 두 발 땅 {:.2}/{:.2} m, 골반 {drop:.3} m, 발 끝 오차 최대 {:.4} m, IK 끄면 골반 +{:.3} m",
        weight(&walk, "Walk"),
        weight(&run, "Run"),
        ground[0],
        ground[1],
        errors.iter().copied().fold(0.0, f64::max),
        off - on
    );
    Ok(())
}
