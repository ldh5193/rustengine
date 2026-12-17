//! M74 AI 스모크: viewer3d에 라이트 프로브 격자를 놓으면 다 구운 뒤 빛나는 초록 상자 옆 그늘진 바닥에 상자 색이 번지고 멀리 갈수록 덜 번지는지, 빛이 두 번 튀면 그늘이 더 밝은지, 격자를 지우면 처음 화면으로 돌아오는지 확인한다.

use std::path::Path;

use anyhow::{Result, bail};
use serde_json::json;

use crate::smoke_util::{Shot, changed, launch, region_mean, set_component, shot};

/// 빛나는 초록 상자 옆의 그늘진 바닥 (960×540 픽셀: x0, y0, x1, y1).
const BLEED: (usize, usize, usize, usize) = (440, 390, 466, 408);
/// 초록 상자에서 먼 그늘 (파란 상자의 그림자).
const FAR: (usize, usize, usize, usize) = (592, 384, 626, 400);

/// 초록이 빨강보다 얼마나 센지.
fn greenness(mean: [f64; 3]) -> f64 {
    mean[1] - mean[0]
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "viewer3d", "-p", "engine_mcp"],
    )?;
    let out = out.join("m74");
    let _ = std::fs::remove_dir_all(&out);
    let (mut child, mut mcp) = launch(
        root,
        &out,
        "viewer3d",
        "xtask-m74",
        &["--headless", "--offscreen", "--size", "960x540"],
    )?;
    mcp.tool("time_step", &json!({ "frames": 10 }))?;
    set_component(
        &mut mcp,
        "Post",
        "PostProcess3d",
        Some("bloom_intensity"),
        json!(0.0),
    )?;
    // 색이 번지는 것만 보이게 색 있는 로컬 빛을 끈다.
    for (name, kind) in [("Lamp", "PointLight"), ("Spot", "SpotLight")] {
        set_component(&mut mcp, name, kind, Some("intensity"), json!(0.0))?;
    }
    // 하늘 환경광을 꺼서 그늘이 격자의 빛으로만 밝아지게 한다.
    set_component(&mut mcp, "Sky", "Sky3d", Some("lighting"), json!(0.0))?;
    set_component(
        &mut mcp,
        "Sky",
        "AmbientLight",
        Some("brightness"),
        json!(0.0),
    )?;
    mcp.tool("time_step", &json!({ "frames": 3 }))?;
    let plain = shot(&mut mcp, &out.join("plain.png"), 2)?;
    mcp.tool(
        "entity_spawn",
        &json!({ "name": "Grid", "components": {
            "Transform": { "translation": { "x": 0.0, "y": 2.5, "z": 0.0 } },
            "LightProbeGrid3d": { "extent": { "x": 8.0, "y": 3.0, "z": 8.0 }, "spacing": 2.0, "bounces": 1 }
        } }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 20 }))?;
    let baking = mcp.tool("render_graph", &json!({}))?;
    mcp.tool("time_step", &json!({ "frames": 50 }))?;
    let once = shot(&mut mcp, &out.join("once.png"), 2)?;
    set_component(
        &mut mcp,
        "Grid",
        "LightProbeGrid3d",
        Some("bounces"),
        json!(2),
    )?;
    mcp.tool("time_step", &json!({ "frames": 110 }))?;
    let baked = mcp.tool("render_graph", &json!({}))?;
    let lit = shot(&mut mcp, &out.join("grid.png"), 2)?;
    mcp.tool("entity_despawn", &json!({ "entity": "Grid" }))?;
    let gone = shot(&mut mcp, &out.join("gone.png"), 3)?;
    mcp.tool("engine_exit", &json!({}))?;
    let _ = child.0.wait();

    let resource = |graph: &serde_json::Value| {
        graph["resources"]
            .as_array()
            .and_then(|r| r.iter().find(|r| r["name"] == json!("probe_grid")))
            .and_then(|r| r["desc"].as_str())
            .unwrap_or_default()
            .to_owned()
    };
    let pass = baking["passes"]
        .as_array()
        .is_some_and(|p| p.iter().any(|p| p["name"] == json!("probe_grid3d")));
    let (during, after) = (resource(&baking), resource(&baked));
    let gain =
        |region| greenness(region_mean(&lit, region)) - greenness(region_mean(&plain, region));
    let (near, far) = (gain(BLEED), gain(FAR));
    let shade = |image: &Shot| region_mean(image, FAR).iter().sum::<f64>() / 3.0;
    let bounce = (shade(&once), shade(&lit));
    let differs = changed(&plain, &lit, 6);
    let back = (greenness(region_mean(&gone, BLEED)) - greenness(region_mean(&plain, BLEED))).abs();
    if !pass
        || !after.contains("끝남")
        || near < 15.0
        || far > near * 0.5
        || bounce.1 < bounce.0 + 1.0
        || differs < 5000
        || back > 3.0
    {
        bail!(
            "M74 어긋남: 굽기 패스 {pass}, 굽는 중 `{during}`, 구운 뒤 `{after}`, 초록-빨강이 상자 옆 그늘에서 {near:+.1} / 먼 그늘에서 {far:+.1}, 먼 그늘 밝기 한 번 튐 {:.1} / 두 번 튐 {:.1}, 격자로 바뀐 픽셀 {differs}, 지운 뒤 상자 옆 그늘의 초록-빨강이 처음과 {back:.1} 다름",
            bounce.0,
            bounce.1
        );
    }
    println!(
        "    M74 라이트 프로브 격자 (AI, viewer3d): {after}, 초록-빨강이 상자 옆 그늘에서 {near:+.1} / 먼 그늘에서 {far:+.1}, 먼 그늘 밝기 한 번 튐 {:.1} → 두 번 튐 {:.1}, 격자로 바뀐 픽셀 {differs}, 지우면 상자 옆 그늘이 처음으로 돌아옴 (차이 {back:.1})",
        bounce.0, bounce.1
    );
    Ok(())
}
