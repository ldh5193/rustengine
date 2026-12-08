//! M65 AI 스모크: viewer3d에서 큰 벽 뒤 물체가 가림 컬링으로 빠지는지(그리기 호출 감소), 켜고 끈 화면이 같은지, 벽을 치우면 물체가 돌아오는지 확인한다.

use std::path::Path;

use anyhow::{Result, bail};
use serde_json::{Value, json};

use crate::mcp_smoke::Mcp;
use crate::smoke_util::{changed, launch, set_component, shot};

/// 색 성분 차이가 이보다 크면 바뀐 픽셀로 센다.
const PIXEL_THRESHOLD: u8 = 2;

/// `stats3d` 설명에서 "이름 N" 숫자.
fn stat(mcp: &mut Mcp, name: &str) -> Result<u64> {
    let graph = mcp.tool("render_graph", &json!({}))?;
    let desc = graph["resources"]
        .as_array()
        .and_then(|r| r.iter().find(|r| r["name"] == json!("stats3d")))
        .and_then(|r| r["desc"].as_str())
        .unwrap_or_default()
        .to_owned();
    Ok(desc
        .split(name)
        .nth(1)
        .and_then(|rest| {
            rest.trim_start()
                .split(|c: char| !c.is_ascii_digit())
                .next()
                .and_then(|n| n.parse().ok())
        })
        .unwrap_or(0))
}

fn occlusion(mcp: &mut Mcp, on: bool) -> Result<()> {
    set_component(
        mcp,
        "Camera",
        "Camera3d",
        Some("occlusion_culling"),
        Value::Bool(on),
    )?;
    mcp.tool("time_step", &json!({ "frames": 8 }))?;
    Ok(())
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "viewer3d", "-p", "engine_mcp"],
    )?;
    let out = out.join("m65");
    let _ = std::fs::remove_dir_all(&out);
    let (mut child, mut mcp) = launch(
        root,
        &out,
        "viewer3d",
        "xtask-m65",
        &["--headless", "--offscreen", "--size", "960x540"],
    )?;
    mcp.tool("time_step", &json!({ "frames": 10 }))?;
    occlusion(&mut mcp, true)?;
    let open = stat(&mut mcp, "가림")?;
    occlusion(&mut mcp, false)?;
    mcp.tool(
        "entity_spawn",
        &json!({ "name": "Wall", "components": {
            "Transform": { "translation": { "x": 2.8, "y": 3.0, "z": 4.1 } },
            "Mesh3d": { "source": { "Cube": { "size": 4.5 } } },
            "Material3d": { "base_color": { "r": 0.5, "g": 0.5, "b": 0.55, "a": 1.0 } }
        } }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 3 }))?;
    let plain = shot(&mut mcp, &out.join("wall_plain.png"), 2)?;
    let calls_plain = stat(&mut mcp, "그리기 호출")?;
    occlusion(&mut mcp, true)?;
    let culled = shot(&mut mcp, &out.join("wall_culled.png"), 2)?;
    let (hidden, calls_culled) = (stat(&mut mcp, "가림")?, stat(&mut mcp, "그리기 호출")?);
    mcp.tool("entity_despawn", &json!({ "entity": "Wall" }))?;
    mcp.tool("time_step", &json!({ "frames": 8 }))?;
    let back = stat(&mut mcp, "가림")?;
    mcp.tool("engine_exit", &json!({}))?;
    let _ = child.0.wait();

    let differing = changed(&plain, &culled, PIXEL_THRESHOLD);
    if open != 0 || hidden < 20 || calls_culled * 2 > calls_plain || differing != 0 || back != 0 {
        bail!(
            "M65 어긋남: 벽 없이 가림 {open}, 벽 뒤 가림 {hidden}, 그리기 호출 {calls_plain} → {calls_culled}, 화면 차이 {differing}픽셀, 벽을 치운 뒤 가림 {back}"
        );
    }
    println!(
        "    M65 가림 컬링 (AI, viewer3d): 벽 없이 가림 {open} → 큰 벽 뒤 물체 {hidden}개 가림, 그리기 호출 {calls_plain} → {calls_culled}, 켜고 끈 화면 차이 {differing}픽셀 → 벽을 치우면 8프레임 안에 가림 {back}"
    );
    Ok(())
}
