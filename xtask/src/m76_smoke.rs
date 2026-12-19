//! M76 AI 스모크: viewer3d 카메라의 `render_scale`을 0.5로 내리면 3D가 절반 크기로 그려지고 화면은 같은 크기로 채워지는지, 원래 화면과 비슷한지, `sharpen`이 윤곽을 또렷하게 하는지, 1로 되돌리면 처음과 같은지 확인한다 (GPU 시간은 참고로 출력).

use std::path::Path;

use anyhow::{Result, bail};
use serde_json::{Value, json};

use crate::mcp_smoke::Mcp;
use crate::smoke_util::{Shot, gray, hard_edges, launch, mean_diff, set_component, shot};

/// 화면 크기 (픽셀).
const SIZE: (u32, u32) = (960, 540);
/// 절반 배율 화면과 원래 화면의 평균 밝기 차 한계 (0..255).
const CLOSE: f64 = 4.0;

fn camera(mcp: &mut Mcp, field: &str, value: f64) -> Result<()> {
    set_component(mcp, "Camera", "Camera3d", Some(field), json!(value))
}

/// 렌더 그래프 자원 설명 (없으면 빈 문자열).
fn resource(graph: &Value, name: &str) -> String {
    graph["resources"]
        .as_array()
        .and_then(|r| r.iter().find(|r| r["name"] == name))
        .and_then(|r| r["desc"].as_str())
        .unwrap_or_default()
        .to_owned()
}

/// 측정값이 도착할 때까지 진행한 뒤 프레임 GPU 시간 (ms).
fn gpu_ms(mcp: &mut Mcp) -> Result<Option<f64>> {
    mcp.tool("time_step", &json!({ "frames": 12 }))?;
    Ok(mcp.tool("stats_frame", &json!({}))?["gpu_ms"].as_f64())
}

fn edges(image: &Shot) -> usize {
    hard_edges(image.0 as usize, &gray(&image.1))
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "viewer3d", "-p", "engine_mcp"],
    )?;
    let out = out.join("m76");
    let _ = std::fs::remove_dir_all(&out);
    let size = format!("{}x{}", SIZE.0, SIZE.1);
    let (mut child, mut mcp) = launch(
        root,
        &out,
        "viewer3d",
        "xtask-m76",
        &["--headless", "--offscreen", "--size", &size],
    )?;
    let full_ms = gpu_ms(&mut mcp)?;
    let full = shot(&mut mcp, &out.join("full.png"), 2)?;
    let full_graph = mcp.tool("render_graph", &json!({}))?;

    camera(&mut mcp, "sharpen", 0.0)?;
    camera(&mut mcp, "render_scale", 0.5)?;
    let half_ms = gpu_ms(&mut mcp)?;
    let soft = shot(&mut mcp, &out.join("half_soft.png"), 2)?;
    let half_graph = mcp.tool("render_graph", &json!({}))?;
    camera(&mut mcp, "sharpen", 1.0)?;
    let sharp = shot(&mut mcp, &out.join("half_sharp.png"), 2)?;

    camera(&mut mcp, "render_scale", 1.0)?;
    let back = shot(&mut mcp, &out.join("back.png"), 2)?;
    mcp.tool("engine_exit", &json!({}))?;
    let _ = child.0.wait();

    let (hdr_full, hdr_half) = (resource(&full_graph, "hdr"), resource(&half_graph, "hdr"));
    let upscale = resource(&half_graph, "upscale");
    let (soft_diff, sharp_diff) = (mean_diff(&full.1, &soft.1), mean_diff(&full.1, &sharp.1));
    let back_diff = mean_diff(&full.1, &back.1);
    let (full_edges, soft_edges, sharp_edges) = (edges(&full), edges(&soft), edges(&sharp));
    if !hdr_full.contains("960×540")
        || !hdr_half.contains("480×270")
        || !upscale.contains("960×540")
        || !resource(&full_graph, "upscale").is_empty()
        || [&soft, &sharp, &back]
            .iter()
            .any(|s| s.0 != SIZE.0 || s.1.len() != full.1.len())
        || soft_diff <= 0.0
        || soft_diff > CLOSE
        || sharp_diff > CLOSE
        || sharp_edges <= soft_edges
        || back_diff > 0.5
    {
        bail!(
            "M76 어긋남: hdr {hdr_full:?} → {hdr_half:?}, upscale {upscale:?}, 원래 화면과의 차 부드럽게 {soft_diff:.2} / 또렷하게 {sharp_diff:.2} / 되돌림 {back_diff:.2}, 윤곽 픽셀 원래 {full_edges} / 부드럽게 {soft_edges} / 또렷하게 {sharp_edges}"
        );
    }
    let ms = |v: Option<f64>| v.map_or_else(|| "측정 못 함".to_owned(), |v| format!("{v:.2} ms"));
    println!(
        "    M76 렌더 배율 (AI, viewer3d 960×540): render_scale 0.5 → 3D를 480×270으로 그려 화면 크기로 키움, 원래 화면과의 평균 차 {soft_diff:.2} (또렷하게 {sharp_diff:.2}), 윤곽 픽셀 원래 {full_edges} / 부드럽게 {soft_edges} / 또렷하게 {sharp_edges}, 1로 되돌리면 차 {back_diff:.2}, GPU 시간 {} → {} (참고)",
        ms(full_ms),
        ms(half_ms)
    );
    Ok(())
}
