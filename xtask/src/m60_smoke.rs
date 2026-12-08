//! M60 AI 스모크: viewer3d에 거울 구와 빨간 상자를 두고, 반사 프로브를 놓으면 거울에 빨간 상자가 비치는지(빨간 픽셀 증가), 다시 굽기 명령이 굽기 횟수를 올리는지 확인한다.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use crate::m15_smoke::connect;
use crate::mcp_smoke::{KillOnDrop, Mcp, exe, wait_for};
use crate::path_str;

/// 거울 구가 보이는 자리(960×540 화면의 x 310..450, y 175..310)의 빨간 픽셀 수 (빨강이 초록·파랑보다 60 넘게 큰 것).
fn reds(mcp: &mut Mcp, path: &Path) -> Result<usize> {
    let _ = std::fs::remove_file(path);
    mcp.tool("render_screenshot", &json!({ "path": path_str(path)? }))?;
    mcp.tool("time_step", &json!({ "frames": 2 }))?;
    wait_for(path, Duration::from_secs(10))?;
    let (width, px) = crate::m19_smoke::rgba(path)?;
    let w = width as usize;
    let mut count = 0;
    for y in 175..310 {
        for x in 310..450 {
            let p = &px[(y * w + x) * 4..(y * w + x) * 4 + 3];
            if p[0] > p[1].saturating_add(60) && p[0] > p[2].saturating_add(60) {
                count += 1;
            }
        }
    }
    Ok(count)
}

fn probes_desc(graph: &Value) -> String {
    graph["resources"]
        .as_array()
        .and_then(|r| r.iter().find(|r| r["name"] == json!("probes")))
        .and_then(|r| r["desc"].as_str())
        .unwrap_or_default()
        .to_owned()
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "viewer3d", "-p", "engine_mcp"],
    )?;
    let out = out.join("m60");
    let _ = std::fs::remove_dir_all(&out);
    let info = out.join("viewer3d.json");
    let child = Command::new(exe(root, "viewer3d"))
        .args(["--headless", "--offscreen", "--size", "960x540"])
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
    let mut mcp = connect(root, &info, "xtask-m60")?;
    mcp.tool("time_pause", &json!({}))?;
    mcp.tool("time_step", &json!({ "frames": 10 }))?;
    mcp.tool(
        "entity_spawn",
        &json!({ "name": "Mirror", "components": {
            "Transform": { "translation": { "x": 0.0, "y": 2.5, "z": 3.0 } },
            "Mesh3d": { "source": { "Sphere": { "radius": 1.0, "segments": 64 } } },
            "Material3d": { "metallic": 1.0, "roughness": 0.05, "base_color": { "r": 0.95, "g": 0.95, "b": 0.95, "a": 1.0 } }
        } }),
    )?;
    mcp.tool(
        "entity_spawn",
        &json!({ "name": "RedBox", "components": {
            "Transform": { "translation": { "x": 2.2, "y": 2.2, "z": 6.6 } },
            "Mesh3d": { "source": { "Cube": { "size": 1.4 } } },
            "Material3d": { "base_color": { "r": 1.0, "g": 0.0, "b": 0.0, "a": 1.0 }, "emissive": { "r": 1.0, "g": 0.0, "b": 0.0, "a": 1.0 }, "emissive_strength": 3000.0 }
        } }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 3 }))?;
    let without = reds(&mut mcp, &out.join("sky_only.png"))?;
    mcp.tool(
        "entity_spawn",
        &json!({ "name": "Probe", "components": {
            "Transform": { "translation": { "x": 0.0, "y": 2.5, "z": 5.0 } },
            "ReflectionProbe3d": { "extent": { "x": 6.0, "y": 4.0, "z": 6.0 } }
        } }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 3 }))?;
    let with = reds(&mut mcp, &out.join("probe.png"))?;
    let first = probes_desc(&mcp.tool("render_graph", &json!({}))?);
    let bake = mcp.tool("render_probe_bake", &json!({}))?;
    mcp.tool("time_step", &json!({ "frames": 3 }))?;
    let second = probes_desc(&mcp.tool("render_graph", &json!({}))?);
    mcp.tool("engine_exit", &json!({}))?;
    let _ = child.0.wait();
    if with < without + 40 || !first.contains("구움 1번") || !second.contains("구움 2번") {
        bail!(
            "M60 어긋남: 빨간 픽셀 하늘만 {without} / 프로브 {with}, 굽기 {first} → {bake} → {second}"
        );
    }
    println!(
        "    M60 반사 프로브 (AI, viewer3d): 거울 구 앞 빨간 상자 — 하늘 반사만 빨간 픽셀 {without} → 프로브를 놓으면 {with} (거울에 비침) → render_probe_bake 뒤 {second}"
    );
    Ok(())
}
