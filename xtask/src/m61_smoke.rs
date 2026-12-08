//! M61 AI 스모크: shrine 사당 위 GPU 파티클(컴퓨트 패스·뿜은 수·끄면 사라지는 픽셀)과 칼 궤적 리본(공격하면 생기고 끝나면 사라짐)을 확인한다.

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

fn resource(graph: &Value, name: &str) -> String {
    graph["resources"]
        .as_array()
        .and_then(|r| r.iter().find(|r| r["name"] == json!(name)))
        .and_then(|r| r["desc"].as_str())
        .unwrap_or_default()
        .to_owned()
}

fn trails(mcp: &mut Mcp) -> Result<u64> {
    Ok(
        mcp.tool("world_query", &json!({ "name": "Trail" }))?["count"]
            .as_u64()
            .unwrap_or(0),
    )
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "shrine", "-p", "engine_mcp"],
    )?;
    let out = out.join("m61");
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
    let mut mcp = connect(root, &info, "xtask-m61")?;
    mcp.tool("time_pause", &json!({}))?;
    mcp.tool("time_step", &json!({ "frames": 10 }))?;
    mcp.tool(
        "component_set",
        &json!({ "entity": "Player", "component": "Transform", "path": "translation", "value": { "x": 0.0, "y": 3.0, "z": 8.0 } }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 90 }))?;
    let graph = mcp.tool("render_graph", &json!({}))?;
    let (w, on) = shot(&mut mcp, &out.join("sparks.png"))?;

    let before = trails(&mut mcp)?;
    mcp.tool("input_key", &json!({ "key": "J" }))?;
    mcp.tool("time_step", &json!({ "frames": 8 }))?;
    let during = trails(&mut mcp)?;
    mcp.tool("time_step", &json!({ "frames": 60 }))?;
    let after = trails(&mut mcp)?;

    mcp.tool(
        "component_set",
        &json!({ "entity": "Sparks", "component": "GpuParticles3d", "path": "playing", "value": false }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 300 }))?;
    let (_, off) = shot(&mut mcp, &out.join("no_sparks.png"))?;
    mcp.tool("engine_exit", &json!({}))?;
    let _ = child.0.wait();
    let mut brighter = 0;
    for y in 60..280 {
        for x in 380..580 {
            let i = (y * w + x) * 4;
            let lum = |p: &[u8]| u32::from(p[i]) + u32::from(p[i + 1]) + u32::from(p[i + 2]);
            if lum(&on) > lum(&off) + 40 {
                brighter += 1;
            }
        }
    }
    let gpu = resource(&graph, "gpu_particles");
    let emitted: u64 = gpu
        .split("뿜은 수")
        .nth(1)
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0);
    let has_pass = graph["passes"]
        .as_array()
        .is_some_and(|p| p.iter().any(|p| p["name"] == json!("particles3d")));
    if !has_pass || emitted < 5000 || brighter < 200 || before != 0 || during != 1 || after != 0 {
        bail!(
            "M61 어긋남: particles3d {has_pass}, {gpu}, 불꽃이 밝힌 픽셀 {brighter}, 궤적 엔티티 칼질 전 {before} / 중 {during} / 뒤 {after}"
        );
    }
    println!(
        "    M61 GPU 파티클·리본 (AI, shrine): 컴퓨트 패스 particles3d — {gpu} → 끄고 5초 뒤 사당 위 {brighter}픽셀 어두워짐 → 칼 궤적 리본: 칼질 전 {before}, 칼질 중 {during}, 끝난 뒤 {after}"
    );
    Ok(())
}
