//! M62 AI 스모크: viewer3d Hero에서 2D 블렌드 스페이스(점 위에서는 그 클립만, 사이에서는 이웃끼리)와 루트 모션(클립의 골반 이동만큼 엔티티가 앞으로, 골반은 제자리)을 확인한다.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use crate::m15_smoke::connect;
use crate::mcp_smoke::{KillOnDrop, Mcp, exe, wait_for};
use crate::path_str;

fn set(mcp: &mut Mcp, param: &str, value: Option<f64>) -> Result<()> {
    let mut args = json!({ "entity": "Hero", "param": param });
    if let Some(v) = value {
        args["value"] = json!(v);
    }
    mcp.tool("anim3d_set", &args)?;
    Ok(())
}

fn weights(status: &Value) -> Vec<(String, f64)> {
    status["blend"].as_array().map_or_else(Vec::new, |b| {
        b.iter()
            .map(|w| {
                (
                    w["clip"].as_str().unwrap_or_default().to_owned(),
                    w["weight"].as_f64().unwrap_or(0.0),
                )
            })
            .collect()
    })
}

fn position(mcp: &mut Mcp) -> Result<[f64; 3]> {
    let e = mcp.tool("entity_get", &json!({ "entity": "Hero" }))?;
    let t = &e["components"]["Transform"]["translation"];
    let n = |k: &str| t[k].as_f64().unwrap_or(0.0);
    Ok([n("x"), n("y"), n("z")])
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "viewer3d", "-p", "engine_mcp"],
    )?;
    let out = out.join("m62");
    let _ = std::fs::remove_dir_all(&out);
    let info = out.join("viewer3d.json");
    let child = Command::new(exe(root, "viewer3d"))
        .args(["--headless", "--offscreen", "--size", "640x360"])
        .args(["--remote", "0", "--remote-info", path_str(&info)?])
        .args(["--log-dir", path_str(&out.join("logs"))?])
        .args(["--journal-dir", path_str(&out.join("journal"))?])
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("viewer3d 실행 실패")?;
    let mut child = KillOnDrop(child);
    wait_for(&info, Duration::from_secs(60))?;
    let mut mcp = connect(root, &info, "xtask-m62")?;
    mcp.tool("time_pause", &json!({}))?;
    mcp.tool("time_step", &json!({ "frames": 10 }))?;

    set(&mut mcp, "strafe", None)?;
    set(&mut mcp, "move_x", Some(1.0))?;
    set(&mut mcp, "move_y", Some(0.0))?;
    mcp.tool("time_step", &json!({ "frames": 20 }))?;
    let corner = weights(&mcp.tool("anim3d_status", &json!({ "entity": "Hero" }))?);
    set(&mut mcp, "move_x", Some(0.5))?;
    set(&mut mcp, "move_y", Some(0.5))?;
    mcp.tool("time_step", &json!({ "frames": 2 }))?;
    let middle = weights(&mcp.tool("anim3d_status", &json!({ "entity": "Hero" }))?);

    for (path, value) in [("root_motion", json!(true)), ("root_bone", json!("Hips"))] {
        mcp.tool(
            "component_set",
            &json!({ "entity": "Hero", "component": "Animator3d", "path": path, "value": value }),
        )?;
    }
    set(&mut mcp, "forward", None)?;
    mcp.tool("time_step", &json!({ "frames": 30 }))?;
    let start = position(&mut mcp)?;
    mcp.tool("time_step", &json!({ "frames": 90 }))?;
    let end = position(&mut mcp)?;
    let status = mcp.tool(
        "anim3d_status",
        &json!({ "entity": "Hero", "bone": "Hips" }),
    )?;
    mcp.tool("engine_exit", &json!({}))?;
    let _ = child.0.wait();

    let moved = ((end[0] - start[0]).powi(2) + (end[2] - start[2]).powi(2)).sqrt();
    let hips = &status["bone"];
    let hip_off = ((hips[0].as_f64().unwrap_or(f64::NAN) - end[0]).powi(2)
        + (hips[2].as_f64().unwrap_or(f64::NAN) - end[2]).powi(2))
    .sqrt();
    let sum: f64 = middle.iter().map(|(_, w)| w).sum();
    let has = |c: &str| middle.iter().any(|(n, w)| n == c && *w > 0.05);
    if corner != vec![("StrafeR".to_owned(), 1.0)]
        || (sum - 1.0).abs() > 1e-4
        || !has("Walk")
        || !has("StrafeR")
        || has("StrafeL")
        || moved < 1.0
        || hip_off > 0.3
    {
        bail!(
            "M62 어긋남: (1,0) {corner:?}, (0.5,0.5) {middle:?}, 루트 모션 1.5초 이동 {moved:.3} m, 골반-엔티티 수평 거리 {hip_off:.3} ({status})"
        );
    }
    println!(
        "    M62 2D 블렌드·루트 모션 (AI, viewer3d Hero): (1,0) → {corner:?}, (0.5,0.5) → {} → 루트 모션 Forward 1.5초: 엔티티 {moved:.2} m 이동, 골반은 엔티티 위 {hip_off:.3} m (제자리)",
        middle
            .iter()
            .map(|(c, w)| format!("{c} {w:.2}"))
            .collect::<Vec<_>>()
            .join(" · ")
    );
    Ok(())
}
