//! M64 AI 스모크: `render_graph`가 패스별 GPU 시간(`gpu_ms`)을 주고 그 합이 `stats_frame`의 `gpu_ms`와 맞는지, SSAO를 켜면 `ssao3d` 패스 시간이 생기는지 확인한다 (GPU 시간 측정을 못 하는 장치는 건너뜀).

use std::path::Path;

use anyhow::{Result, bail};
use serde_json::json;

use crate::mcp_smoke::Mcp;
use crate::smoke_util::{launch, set_component};

/// 패스 시간 합과 프레임 전체 시간이 이 비율 안에서 맞아야 한다.
const TOLERANCE: f64 = 0.25;

/// 패스 이름과 GPU 시간 (ms).
type PassTimes = Vec<(String, f64)>;

/// 측정값이 도착할 때까지 진행한 뒤 (패스별 시간, 프레임 전체 시간).
fn timings(mcp: &mut Mcp) -> Result<(PassTimes, Option<f64>)> {
    mcp.tool("time_step", &json!({ "frames": 12 }))?;
    let graph = mcp.tool("render_graph", &json!({}))?;
    let frame = mcp.tool("stats_frame", &json!({}))?;
    let passes = graph["passes"].as_array().map_or_else(Vec::new, |p| {
        p.iter()
            .filter_map(|p| Some((p["name"].as_str()?.to_owned(), p["gpu_ms"].as_f64()?)))
            .collect()
    });
    Ok((passes, frame["gpu_ms"].as_f64()))
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "viewer3d", "-p", "engine_mcp"],
    )?;
    let out = out.join("m64");
    let _ = std::fs::remove_dir_all(&out);
    let (mut child, mut mcp) = launch(
        root,
        &out,
        "viewer3d",
        "xtask-m64",
        &["--headless", "--offscreen", "--size", "960x540"],
    )?;
    let (plain, total) = timings(&mut mcp)?;
    let Some(total) = total.filter(|_| !plain.is_empty()) else {
        mcp.tool("engine_exit", &json!({}))?;
        let _ = child.0.wait();
        println!("    M64 성능 측정: 건너뜀 — 이 GPU는 타임스탬프 쿼리를 지원하지 않음");
        return Ok(());
    };
    set_component(
        &mut mcp,
        "Post",
        "PostProcess3d",
        Some("ambient_occlusion"),
        json!(1.0),
    )?;
    let (with_ao, _) = timings(&mut mcp)?;
    mcp.tool("engine_exit", &json!({}))?;
    let _ = child.0.wait();

    let sum: f64 = plain.iter().map(|(_, ms)| ms).sum();
    let ssao = with_ao
        .iter()
        .find(|(name, _)| name == "ssao3d")
        .map(|(_, ms)| *ms);
    let has = |name: &str| plain.iter().any(|(n, _)| n == name);
    if !has("opaque3d")
        || !has("tonemap")
        || plain.iter().any(|(n, _)| n == "ssao3d")
        || (sum - total).abs() > total * TOLERANCE
        || ssao.is_none_or(|ms| ms <= 0.0)
    {
        bail!(
            "M64 어긋남: 패스 {plain:?} (합 {sum:.3}) / 프레임 {total:.3} ms, SSAO 켠 뒤 {with_ao:?}"
        );
    }
    println!(
        "    M64 성능 측정 (AI, viewer3d 960×540): 패스 {}개 GPU 시간 합 {sum:.2} ms ≈ 프레임 {total:.2} ms (가장 큰 것 {}) → SSAO 켜면 ssao3d {:.2} ms",
        plain.len(),
        plain
            .iter()
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map_or_else(String::new, |(n, ms)| format!("{n} {ms:.2} ms")),
        ssao.unwrap_or(0.0)
    );
    Ok(())
}
