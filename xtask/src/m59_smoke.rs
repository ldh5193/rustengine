//! M59 AI 스모크: viewer3d에서 TAA가 가장자리 계단을 줄이는지(멈춘 화면), 카메라가 돌 때 재투영이 맞아 잔상이 적은지(같은 자세의 AA 없는 화면과 차이) 확인한다.

use std::path::Path;

use crate::smoke_util::{gray, hard_edges, launch, mean_diff, set_component, shot};
use anyhow::{Result, bail};
use serde_json::json;

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "viewer3d", "-p", "engine_mcp"],
    )?;
    let out = out.join("m59");
    let _ = std::fs::remove_dir_all(&out);
    let (mut child, mut mcp) = launch(
        root,
        &out,
        "viewer3d",
        "xtask-m59",
        &["--headless", "--offscreen", "--size", "960x540"],
    )?;
    mcp.tool("time_step", &json!({ "frames": 10 }))?;
    set_component(
        &mut mcp,
        "Camera",
        "Camera3d",
        Some("antialias"),
        json!(false),
    )?;
    mcp.tool("time_step", &json!({ "frames": 2 }))?;
    let plain = shot(&mut mcp, &out.join("plain.png"), 2)?;
    set_component(&mut mcp, "Camera", "Camera3d", Some("taa"), json!(true))?;
    mcp.tool("time_step", &json!({ "frames": 20 }))?;
    let graph = mcp.tool("render_graph", &json!({}))?;
    let still = shot(&mut mcp, &out.join("taa_still.png"), 2)?;
    let still_diff = mean_diff(&plain.1, &still.1);

    let mut yaw = 0.6;
    for _ in 0..10 {
        yaw += 0.03;
        set_component(&mut mcp, "Camera", "Orbit", Some("yaw"), json!(yaw))?;
        mcp.tool("time_step", &json!({ "frames": 1 }))?;
    }
    let moving = shot(&mut mcp, &out.join("taa_moving.png"), 2)?;
    set_component(&mut mcp, "Camera", "Camera3d", Some("taa"), json!(false))?;
    mcp.tool("time_step", &json!({ "frames": 1 }))?;
    let reference = shot(&mut mcp, &out.join("moving_plain.png"), 2)?;
    mcp.tool("engine_exit", &json!({}))?;
    let _ = child.0.wait();
    let moving_diff = mean_diff(&moving.1, &reference.1);
    let (before, after) = (
        hard_edges(plain.0 as usize, &gray(&plain.1)),
        hard_edges(still.0 as usize, &gray(&still.1)),
    );
    let has_pass = graph["passes"]
        .as_array()
        .is_some_and(|p| p.iter().any(|p| p["name"] == json!("taa3d")));
    if !has_pass || after * 2 > before || moving_diff > 6.0 {
        bail!(
            "M59 어긋남: taa3d 패스 {has_pass}, 거친 가장자리 {before} → {after}, 멈춤 차 {still_diff:.2}, 카메라 돌 때 차 {moving_diff:.2}"
        );
    }
    println!(
        "    M59 TAA (AI, viewer3d): 거친 가장자리 {before} → {after} ({}% 줄어듦), 멈춘 화면 평균 차 {still_diff:.2} → 카메라 10프레임 회전 뒤 같은 자세의 AA 없는 화면과 평균 차 {moving_diff:.2} (재투영)",
        100 - after * 100 / before.max(1)
    );
    Ok(())
}
