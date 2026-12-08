//! M56 AI 스모크: shrine에서 데칼(시작 룬)이 땅에 찍히는지(켬·끔 픽셀), 칼에 맞은 골렘에서 메시 파편이 튀어 땅 높이에 멈추는지 확인한다.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use crate::m15_smoke::connect;
use crate::mcp_smoke::{KillOnDrop, Mcp, exe, wait_for};
use crate::path_str;

fn shot(mcp: &mut Mcp, path: &Path) -> Result<(usize, Vec<u8>)> {
    let _ = std::fs::remove_file(path);
    mcp.tool("render_screenshot", &json!({ "path": path_str(path)? }))?;
    mcp.tool("time_step", &json!({ "frames": 2 }))?;
    wait_for(path, Duration::from_secs(10))?;
    let (w, px) = crate::m19_smoke::rgba(path)?;
    Ok((w as usize, px))
}

fn debris(stats: &Value) -> Option<Value> {
    stats["emitters3d"]
        .as_array()?
        .iter()
        .find(|e| e["mesh"] == json!(true))
        .cloned()
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "shrine", "-p", "engine_mcp"],
    )?;
    let out = out.join("m56");
    let _ = std::fs::remove_dir_all(&out);
    let info = out.join("shrine.json");
    let child = Command::new(exe(root, "shrine"))
        .args(["--headless", "--offscreen", "--size", "960x540"])
        .args(["--remote", "0", "--remote-info", path_str(&info)?])
        .args(["--log-dir", path_str(&out.join("logs"))?])
        .args(["--journal-dir", path_str(&out.join("journal"))?])
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("shrine 실행 실패")?;
    let mut child = KillOnDrop(child);
    wait_for(&info, Duration::from_secs(60))?;
    let mut mcp = connect(root, &info, "xtask-m56")?;
    mcp.tool("time_pause", &json!({}))?;
    mcp.tool("time_step", &json!({ "frames": 30 }))?;

    let (w, on) = shot(&mut mcp, &out.join("rune_on.png"))?;
    let graph = mcp.tool("render_graph", &json!({}))?;
    mcp.tool(
        "component_set",
        &json!({ "entity": "StartRune", "component": "Decal3d", "path": "color", "value": { "r": 0.35, "g": 0.85, "b": 1.0, "a": 0.0 } }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 2 }))?;
    let (_, off) = shot(&mut mcp, &out.join("rune_off.png"))?;
    let mut changed = 0;
    for y in 250..330 {
        for x in 400..560 {
            let i = (y * w + x) * 4;
            let d: u32 = (0..3)
                .map(|c| u32::from(on[i + c].abs_diff(off[i + c])))
                .sum();
            if d > 30 {
                changed += 1;
            }
        }
    }
    let passes: Vec<&str> = graph["passes"].as_array().map_or_else(Vec::new, |p| {
        p.iter().filter_map(|p| p["name"].as_str()).collect()
    });

    mcp.tool(
        "component_set",
        &json!({ "entity": "Golem1", "component": "Transform", "path": "translation", "value": { "x": 0.0, "y": 3.0, "z": 23.4 } }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 40 }))?;
    let golem = mcp.tool("entity_get", &json!({ "entity": "Golem1" }))?;
    let ground = golem["components"]["Transform"]["translation"]["y"]
        .as_f64()
        .unwrap_or(f64::NAN);
    mcp.tool("input_key", &json!({ "key": "J" }))?;
    mcp.tool("time_step", &json!({ "frames": 12 }))?;
    let flying = mcp.tool("particle_stats", &json!({}))?;
    mcp.tool("time_step", &json!({ "frames": 80 }))?;
    let landed = mcp.tool("particle_stats", &json!({}))?;
    mcp.tool("engine_exit", &json!({}))?;
    let _ = child.0.wait();

    let (Some(flying), Some(landed)) = (debris(&flying), debris(&landed)) else {
        bail!("M56: 메시 파편 이미터가 없음 (칼이 골렘에 닿지 않음?)");
    };
    let alive = flying["alive"].as_u64().unwrap_or(0);
    let top = flying["lowest"].as_f64().unwrap_or(f64::NAN);
    let rest = landed["lowest"].as_f64().unwrap_or(f64::NAN);
    if changed < 500
        || !passes.contains(&"decal3d")
        || !passes.contains(&"transparent3d")
        || alive < 10
        || (rest - ground).abs() > 0.05
        || top <= rest
    {
        bail!(
            "M56 어긋남: 룬 데칼로 바뀐 픽셀 {changed}, 패스 {passes:?}, 파편 {flying} → {landed}, 골렘 발 높이 {ground:.3}"
        );
    }
    println!(
        "    M56 효과 (AI, shrine): 시작 룬 데칼 켬·끔 → {changed}픽셀 바뀜 (패스 opaque3d → decal3d → transparent3d, MSAA 4×) → 칼에 맞은 골렘에서 메시 파편 {alive}개, 12프레임 뒤 가장 낮은 것 {top:.2} m → 92프레임 뒤 {rest:.3} m (골렘 발 {ground:.3} m)"
    );
    Ok(())
}
