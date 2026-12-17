//! M73 AI 스모크: viewer3d에서 바닥을 거울처럼 만들고 화면 공간 반사를 켜면 캐릭터가 발밑 바닥에 비치는지, 멈춘 물결에서 물의 굴절을 켜면 물속 상자 둘레가 일그러져 보이는지 확인한다.

use std::path::Path;

use anyhow::{Result, bail};
use serde_json::json;

use crate::smoke_util::{Shot, changed, launch, set_component, shot};

/// 캐릭터 발밑 바닥 (960×540 픽셀: x0, y0, x1, y1) — 캐릭터가 비치는 자리.
const MIRROR: (usize, usize, usize, usize) = (440, 415, 520, 520);
/// 물에 잠긴 상자 둘레.
const POOL: (usize, usize, usize, usize) = (560, 330, 760, 450);

/// 영역만 잘라 낸 화면.
fn crop(image: &Shot, (x0, y0, x1, y1): (usize, usize, usize, usize)) -> Shot {
    let width = image.0 as usize;
    let mut out = Vec::with_capacity((x1 - x0) * (y1 - y0) * 4);
    for y in y0..y1 {
        out.extend_from_slice(&image.1[(y * width + x0) * 4..(y * width + x1) * 4]);
    }
    (u32::try_from(x1 - x0).unwrap_or(0), out)
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "viewer3d", "-p", "engine_mcp"],
    )?;
    let out = out.join("m73");
    let _ = std::fs::remove_dir_all(&out);
    let (mut child, mut mcp) = launch(
        root,
        &out,
        "viewer3d",
        "xtask-m73",
        &["--headless", "--offscreen", "--size", "960x540"],
    )?;
    mcp.tool("time_step", &json!({ "frames": 10 }))?;
    let post = |mcp: &mut _, field: &str, value: f64| {
        set_component(mcp, "Post", "PostProcess3d", Some(field), json!(value))
    };
    post(&mut mcp, "bloom_intensity", 0.0)?;
    for (field, value) in [("roughness", 0.1), ("metallic", 1.0)] {
        set_component(&mut mcp, "Floor", "Material3d", Some(field), json!(value))?;
    }
    mcp.tool("time_step", &json!({ "frames": 3 }))?;
    let plain = shot(&mut mcp, &out.join("plain.png"), 2)?;
    post(&mut mcp, "screen_reflections", 1.0)?;
    mcp.tool("time_step", &json!({ "frames": 4 }))?;
    let graph = mcp.tool("render_graph", &json!({}))?;
    let mirrored = shot(&mut mcp, &out.join("reflections.png"), 2)?;
    post(&mut mcp, "screen_reflections", 0.0)?;

    // 물: 상자가 반쯤 잠기는 맑은 물, 물결은 멈춰 둔다. 굴절을 켜면 물속만 일그러진다.
    mcp.tool(
        "entity_spawn",
        &json!({ "name": "Pool", "components": {
            "Transform": { "translation": { "x": 2.8, "y": 0.5, "z": 1.8 } },
            "Water3d": { "size": { "x": 5.0, "y": 5.0 }, "wave_strength": 2.0, "wave_length": 1.5, "wave_speed": 0.0,
                "color": { "r": 0.05, "g": 0.22, "b": 0.28, "a": 0.2 } }
        } }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 4 }))?;
    let flat = shot(&mut mcp, &out.join("flat.png"), 2)?;
    let flat_again = shot(&mut mcp, &out.join("flat_again.png"), 2)?;
    set_component(&mut mcp, "Pool", "Water3d", Some("refraction"), json!(1.5))?;
    mcp.tool("time_step", &json!({ "frames": 4 }))?;
    let graph_water = mcp.tool("render_graph", &json!({}))?;
    let refracted = shot(&mut mcp, &out.join("refracted.png"), 2)?;
    // MSAA에서도 반사·굴절이 같은 길로 그려진다.
    set_component(&mut mcp, "Camera", "Camera3d", Some("msaa"), json!(4))?;
    post(&mut mcp, "screen_reflections", 1.0)?;
    mcp.tool("time_step", &json!({ "frames": 4 }))?;
    let multisampled = shot(&mut mcp, &out.join("msaa.png"), 2)?;
    mcp.tool("engine_exit", &json!({}))?;
    let _ = child.0.wait();

    let pool = |image: &Shot| crop(image, POOL);
    let still = changed(&pool(&flat), &pool(&flat_again), 24);
    let bent = changed(&pool(&flat), &pool(&refracted), 24);
    let mirror = |image: &Shot| crop(image, MIRROR);
    let reflected = changed(&mirror(&plain), &mirror(&mirrored), 24);
    let msaa = (
        changed(&mirror(&plain), &mirror(&multisampled), 24),
        changed(&pool(&flat), &pool(&multisampled), 24),
    );
    let has = |graph: &serde_json::Value, list: &str, name: &str| {
        graph[list]
            .as_array()
            .is_some_and(|p| p.iter().any(|p| p["name"] == json!(name)))
    };
    let copied = has(&graph, "passes", "scene_color3d") && has(&graph, "resources", "scene_color");
    let opaque = has(&graph_water, "passes", "opaque_color3d");
    if reflected < 1500
        || !copied
        || !opaque
        || still > 50
        || bent < 300
        || msaa.0 < 1500
        || msaa.1 < 300
    {
        bail!(
            "M73 어긋남: 캐릭터 발밑에서 반사로 바뀐 픽셀 {reflected}, 장면 색 복사 패스·자원 {copied}, 불투명 색 복사 패스 {opaque}, 물속에서 바뀐 픽셀 굴절 끔 {still} / 켬 {bent}, MSAA 4×에서 반사 {} / 굴절 {}",
            msaa.0,
            msaa.1
        );
    }
    println!(
        "    M73 화면 공간 반사·물 굴절 (AI, viewer3d): 거울 바닥의 캐릭터 발밑 {reflected}픽셀이 반사로 바뀜, 멈춘 물에서 굴절을 켜면 물속 {bent}픽셀이 일그러짐 (끄고 다시 찍으면 {still}), MSAA 4×에서도 반사 {}·굴절 {}픽셀",
        msaa.0, msaa.1
    );
    Ok(())
}
