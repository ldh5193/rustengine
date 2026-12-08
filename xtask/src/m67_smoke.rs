//! M67 AI 스모크: shrine에 물을 놓으면 그 자리가 물색으로 바뀌고 물결이 시간에 따라 움직이는지, 체적 안개를 켜면 먼 곳이 밝아지고(가까운 땅은 그대로) 큰 지붕으로 해를 가리면 그 빛이 줄어드는지 확인한다.

use std::path::Path;

use anyhow::{Result, bail};
use serde_json::json;

use crate::smoke_util::{Shot, changed, launch, set_component, shot};

/// 물이 놓이는 화면 영역 (960×540 픽셀: x0, y0, x1, y1).
const POND: (usize, usize, usize, usize) = (300, 230, 700, 300);
/// 먼 언덕.
const FAR: (usize, usize, usize, usize) = (0, 90, 960, 160);
/// 발밑 땅.
const NEAR: (usize, usize, usize, usize) = (0, 420, 960, 540);

/// 영역의 평균 (빨강, 초록, 파랑).
fn mean(image: &Shot, (x0, y0, x1, y1): (usize, usize, usize, usize)) -> [f64; 3] {
    let width = image.0 as usize;
    let mut sum = [0.0; 3];
    let mut n = 0.0;
    for y in y0..y1 {
        for x in x0..x1 {
            let i = (y * width + x) * 4;
            for (c, s) in sum.iter_mut().enumerate() {
                *s += f64::from(image.1[i + c]);
            }
            n += 1.0;
        }
    }
    sum.map(|s| s / n)
}

fn brightness(image: &Shot, region: (usize, usize, usize, usize)) -> f64 {
    mean(image, region).iter().sum::<f64>() / 3.0
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "shrine", "-p", "engine_mcp"],
    )?;
    let out = out.join("m67");
    let _ = std::fs::remove_dir_all(&out);
    let (mut child, mut mcp) = launch(
        root,
        &out,
        "shrine",
        "xtask-m67",
        &["--headless", "--offscreen", "--size", "960x540"],
    )?;
    // 씬에 든 연못과 체적 안개를 끈 화면에서 시작한다.
    mcp.tool("entity_despawn", &json!({ "entity": "Pond" }))?;
    set_component(&mut mcp, "Sky", "Fog3d", Some("volumetric"), json!(0.0))?;
    mcp.tool("time_step", &json!({ "frames": 30 }))?;
    let dry = shot(&mut mcp, &out.join("dry.png"), 2)?;
    mcp.tool(
        "entity_spawn",
        &json!({ "name": "Pond", "components": {
            "Transform": { "translation": { "x": 0.0, "y": 2.75, "z": 19.0 } },
            "Water3d": { "size": { "x": 14.0, "y": 10.0 } }
        } }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 3 }))?;
    let wet = shot(&mut mcp, &out.join("water.png"), 2)?;
    mcp.tool("time_step", &json!({ "frames": 30 }))?;
    let later = shot(&mut mcp, &out.join("water_later.png"), 2)?;

    set_component(&mut mcp, "Sky", "Fog3d", Some("volumetric"), json!(1.0))?;
    mcp.tool("time_step", &json!({ "frames": 3 }))?;
    let graph = mcp.tool("render_graph", &json!({}))?;
    let hazy = shot(&mut mcp, &out.join("volumetric.png"), 2)?;
    mcp.tool(
        "entity_spawn",
        &json!({ "name": "Roof", "components": {
            "Transform": { "translation": { "x": 0.0, "y": 40.0, "z": 0.0 }, "scale": { "x": 400.0, "y": 1.0, "z": 400.0 } },
            "Mesh3d": { "source": { "Cube": { "size": 1.0 } } }
        } }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 3 }))?;
    let roofed = shot(&mut mcp, &out.join("roofed.png"), 2)?;
    set_component(&mut mcp, "Sky", "Fog3d", Some("volumetric"), json!(0.0))?;
    mcp.tool("time_step", &json!({ "frames": 3 }))?;
    let roofed_plain = shot(&mut mcp, &out.join("roofed_plain.png"), 2)?;
    mcp.tool("engine_exit", &json!({}))?;
    let _ = child.0.wait();

    let (before, after) = (mean(&dry, POND), mean(&wet, POND));
    let blue = (after[2] - after[0]) - (before[2] - before[0]);
    let moving = changed(&wet, &later, 6);
    let lit = brightness(&hazy, FAR) - brightness(&later, FAR);
    let near = (brightness(&hazy, NEAR) - brightness(&later, NEAR)).abs();
    let shaded = brightness(&roofed, FAR) - brightness(&roofed_plain, FAR);
    let has_pass = graph["passes"]
        .as_array()
        .is_some_and(|p| p.iter().any(|p| p["name"] == json!("volumetric3d")));
    if blue < 30.0 || moving < 2000 || !has_pass || lit < 4.0 || near > 3.0 || shaded > lit * 0.5 {
        bail!(
            "M67 어긋남: 물 자리 파랑−빨강 변화 {blue:.1}, 0.5초 뒤 바뀐 픽셀 {moving}, volumetric3d 패스 {has_pass}, 먼 곳 밝아짐 {lit:.1} / 가까운 땅 {near:.1}, 지붕 아래 {shaded:.1}"
        );
    }
    println!(
        "    M67 물·체적 안개 (AI, shrine): 물을 놓으면 그 자리 파랑−빨강 +{blue:.0}, 0.5초 뒤 물결로 {moving}픽셀 바뀜 → 체적 안개 켬: 먼 언덕 +{lit:.1} (발밑 {near:.1}), 지붕으로 해를 가리면 +{shaded:.1}"
    );
    Ok(())
}
