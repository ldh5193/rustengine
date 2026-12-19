//! M78 AI 스모크: viewer3d를 절반 배율로 그릴 때 TAA를 켜면 프레임을 화면 크기 이력에 모아 키우는지(자원 `upscale`), 그 화면이 톤매핑에서 키운 화면보다 화면 배율 그대로의 TAA 화면에 가까운지, 카메라를 돌린 뒤에도 가까운지 확인한다.

use std::path::Path;

use anyhow::{Result, bail};
use serde_json::{Value, json};

use crate::mcp_smoke::Mcp;
use crate::smoke_util::{Shot, gray, hard_edges, launch, mean_diff, set_component, shot};

/// 이력이 다 모일 때까지 진행하는 틱 수.
const SETTLE: u32 = 80;
/// 카메라를 돌린 뒤 같은 자세의 화면 배율 화면과의 평균 밝기 차 한계 (0..255).
const MOVED: f64 = 3.0;

fn camera(mcp: &mut Mcp, field: &str, value: Value) -> Result<()> {
    set_component(mcp, "Camera", "Camera3d", Some(field), value)
}

fn upscale(mcp: &mut Mcp) -> Result<String> {
    let graph = mcp.tool("render_graph", &json!({}))?;
    Ok(graph["resources"]
        .as_array()
        .and_then(|r| r.iter().find(|r| r["name"] == "upscale"))
        .and_then(|r| r["desc"].as_str())
        .unwrap_or_default()
        .to_owned())
}

fn edges(image: &Shot) -> usize {
    hard_edges(image.0 as usize, &gray(&image.1))
}

/// 카메라를 조금씩 열 번 돌린 뒤 찍는다.
fn turned(mcp: &mut Mcp, path: &Path) -> Result<Shot> {
    let mut yaw = 0.6;
    for _ in 0..10 {
        yaw += 0.03;
        set_component(mcp, "Camera", "Orbit", Some("yaw"), json!(yaw))?;
        mcp.tool("time_step", &json!({ "frames": 1 }))?;
    }
    let image = shot(mcp, path, 1)?;
    set_component(mcp, "Camera", "Orbit", Some("yaw"), json!(0.6))?;
    Ok(image)
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "viewer3d", "-p", "engine_mcp"],
    )?;
    let out = out.join("m78");
    let _ = std::fs::remove_dir_all(&out);
    let (mut child, mut mcp) = launch(
        root,
        &out,
        "viewer3d",
        "xtask-m78",
        &["--headless", "--offscreen", "--size", "960x540"],
    )?;
    camera(&mut mcp, "sharpen", json!(0.0))?;
    camera(&mut mcp, "taa", json!(true))?;
    let full = shot(&mut mcp, &out.join("full_taa.png"), SETTLE)?;
    let full_turned = turned(&mut mcp, &out.join("full_turned.png"))?;

    camera(&mut mcp, "taa", json!(false))?;
    camera(&mut mcp, "render_scale", json!(0.5))?;
    let spatial = shot(&mut mcp, &out.join("half_spatial.png"), SETTLE)?;
    let spatial_desc = upscale(&mut mcp)?;

    camera(&mut mcp, "taa", json!(true))?;
    let temporal = shot(&mut mcp, &out.join("half_temporal.png"), SETTLE)?;
    let temporal_desc = upscale(&mut mcp)?;
    let temporal_turned = turned(&mut mcp, &out.join("half_turned.png"))?;
    mcp.tool("engine_exit", &json!({}))?;
    let _ = child.0.wait();

    let spatial_diff = mean_diff(&full.1, &spatial.1);
    let temporal_diff = mean_diff(&full.1, &temporal.1);
    let turned_diff = mean_diff(&full_turned.1, &temporal_turned.1);
    let (full_edges, spatial_edges, temporal_edges) =
        (edges(&full), edges(&spatial), edges(&temporal));
    if !spatial_desc.contains("톤매핑")
        || !temporal_desc.contains("TAA")
        || temporal.1.len() != full.1.len()
        || temporal_diff >= spatial_diff * 0.8
        || turned_diff > MOVED
    {
        bail!(
            "M78 어긋남: upscale {spatial_desc:?} → {temporal_desc:?}, 화면 배율 TAA 화면과의 차 — 톤매핑에서 키움 {spatial_diff:.2} / 이력에 모음 {temporal_diff:.2} / 카메라 돌린 뒤 {turned_diff:.2}, 윤곽 픽셀 {full_edges} / {spatial_edges} / {temporal_edges}"
        );
    }
    println!(
        "    M78 시간 업스케일 (AI, viewer3d 960×540, 절반 배율): 화면 배율 TAA 화면과의 평균 차 — 톤매핑에서 키움 {spatial_diff:.2} → TAA 이력에 모음 {temporal_diff:.2}, 카메라 10프레임 회전 뒤 {turned_diff:.2}, 윤곽 픽셀 화면 배율 {full_edges} / 톤매핑 {spatial_edges} / 이력 {temporal_edges}"
    );
    Ok(())
}
