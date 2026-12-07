//! M41 AI 스모크: `physics_sandbox`에서 다각형이 바닥에 서고, 다리(핀 관절)·진자(막대 관절)가 길이를 지키고, 총알(연속 충돌)이 얇은 벽에서 멈추는지 확인한다.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use crate::m15_smoke::connect;
use crate::mcp_smoke::{KillOnDrop, Mcp, exe, wait_for};
use crate::path_str;

const FLOOR_Y: f64 = -300.0;

fn x_of(mcp: &mut Mcp, entity: &str) -> Result<(f64, f64)> {
    let t = mcp.tool("entity_get", &json!({ "entity": entity }))?["components"]["Transform"]["translation"].clone();
    Ok((
        t["x"].as_f64().unwrap_or_default(),
        t["y"].as_f64().unwrap_or_default(),
    ))
}

fn spawn(mcp: &mut Mcp, name: &str, components: Value) -> Result<()> {
    mcp.tool(
        "entity_spawn",
        &json!({ "name": name, "components": components }),
    )?;
    Ok(())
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
    let out = out.join("m41");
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
    let mut mcp = connect(root, &info, "xtask-m41")?;
    mcp.tool("time_pause", &json!({}))?;
    spawn(
        &mut mcp,
        "Wedge",
        json!({
            "Transform": { "translation": { "x": 0.0, "y": FLOOR_Y + 120.0 } },
            "Collider": { "shape": { "Polygon": { "points": [{ "x": -20.0, "y": -10.0 }, { "x": 20.0, "y": -10.0 }, { "x": 0.0, "y": 20.0 }] } } },
            "RigidBody": {},
        }),
    )?;
    spawn(
        &mut mcp,
        "Thin",
        json!({
            "Transform": { "translation": { "x": 560.0, "y": FLOOR_Y + 200.0 } },
            "Collider": { "shape": { "Box": { "half": { "x": 1.0, "y": 60.0 } } } },
        }),
    )?;
    for (name, y, bullet) in [("Bullet", 215.0, true), ("Plain", 185.0, false)] {
        spawn(
            &mut mcp,
            name,
            json!({
                "Transform": { "translation": { "x": 360.0, "y": FLOOR_Y + y } },
                "Collider": { "shape": { "Circle": { "radius": 2.0 } } },
                "RigidBody": { "gravity_scale": 0.0, "bullet": bullet },
                "Velocity": { "linear": { "x": 7000.0, "y": 0.0 } },
            }),
        )?;
    }
    mcp.tool("time_step", &json!({ "frames": 180 }))?;
    let wedge = x_of(&mut mcp, "Wedge")?;
    let bullet = x_of(&mut mcp, "Bullet")?;
    let plain = x_of(&mut mcp, "Plain")?;
    let joints = mcp.tool("physics_joints", &json!({}))?;
    mcp.tool("engine_exit", &json!({}))?;
    let _ = game.0.wait();
    let list = joints["joints"].as_array().cloned().unwrap_or_default();
    let worst = list
        .iter()
        .filter_map(|j| j["error"].as_f64())
        .map(f64::abs)
        .fold(0.0, f64::max);
    if (wedge.1 - (FLOOR_Y + 10.0)).abs() > 1.0
        || bullet.0 >= 560.0
        || plain.0 <= 560.0
        || list.len() < 6
        || worst > 2.0
    {
        bail!("물리 보강이 어긋남: 쐐기 {wedge:?}, 총알 {bullet:?}, 보통 {plain:?}, 관절 {joints}");
    }
    println!(
        "    M41 2D 물리 보강 (AI, physics_sandbox): 삼각형 쐐기 바닥 위 y {:.1} → 얇은 벽(2) 앞 총알 x {:.1} / 보통 강체는 지나쳐 x {:.1} → 관절 {}개 최대 오차 {worst:.2}",
        wedge.1,
        bullet.0,
        plain.0,
        list.len()
    );
    Ok(())
}
