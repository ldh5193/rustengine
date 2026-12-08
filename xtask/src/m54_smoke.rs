//! M54 AI 스모크: SSAO가 물체 접점만 어둡게 하는지(viewer3d 스크린숏 끔·켬, 빈 바닥은 그대로), MSAA 4×가 가장자리 계단을 줄이는지 확인한다.

use std::path::Path;

use anyhow::{Result, bail};
use serde_json::json;

use crate::mcp_smoke::Mcp;
use crate::smoke_util::{gray, hard_edges, launch, set_component_step, shot};

/// 스크린숏을 (너비, 픽셀 밝기)로 찍는다.
fn gray_shot(mcp: &mut Mcp, path: &Path) -> Result<(usize, Vec<u32>)> {
    let (width, pixels) = shot(mcp, path, 2)?;
    Ok((width as usize, gray(&pixels)))
}

fn edges((width, gray): &(usize, Vec<u32>)) -> usize {
    hard_edges(*width, gray)
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "viewer3d", "-p", "engine_mcp"],
    )?;
    let out = out.join("m54");
    let _ = std::fs::remove_dir_all(&out);
    let (mut child, mut mcp) = launch(
        root,
        &out,
        "viewer3d",
        "xtask-m54",
        &["--headless", "--offscreen", "--size", "960x540"],
    )?;
    mcp.tool("time_step", &json!({ "frames": 10 }))?;

    let off = gray_shot(&mut mcp, &out.join("ao_off.png"))?;
    set_component_step(
        &mut mcp,
        "Post",
        "PostProcess3d",
        "ambient_occlusion",
        json!(1.0),
    )?;
    let graph = mcp.tool("render_graph", &json!({}))?;
    let on = gray_shot(&mut mcp, &out.join("ao_on.png"))?;
    let w = off.0;
    let darker = |x0: usize, x1: usize, y0: usize, y1: usize| {
        let mut n = 0;
        for y in y0..y1 {
            for x in x0..x1 {
                if off.1[y * w + x] > on.1[y * w + x] + 8 {
                    n += 1;
                }
            }
        }
        n
    };
    let near = darker(280, 680, 220, 440);
    let empty = darker(700, 940, 440, 530);
    let passes: Vec<&str> = graph["passes"].as_array().map_or_else(Vec::new, |p| {
        p.iter().filter_map(|p| p["name"].as_str()).collect()
    });

    set_component_step(
        &mut mcp,
        "Post",
        "PostProcess3d",
        "ambient_occlusion",
        json!(0.0),
    )?;
    set_component_step(&mut mcp, "Camera", "Camera3d", "antialias", json!(false))?;
    let single = edges(&gray_shot(&mut mcp, &out.join("msaa1.png"))?);
    set_component_step(&mut mcp, "Camera", "Camera3d", "msaa", json!(4))?;
    let multi = edges(&gray_shot(&mut mcp, &out.join("msaa4.png"))?);
    mcp.tool("engine_exit", &json!({}))?;
    let _ = child.0.wait();

    if near < 1000
        || empty > 20
        || !passes.contains(&"depth3d")
        || !passes.contains(&"ssao3d")
        || multi * 100 > single * 85
    {
        bail!(
            "M54 어긋남: SSAO 어두워진 픽셀 물체 주변 {near} / 빈 바닥 {empty}, 패스 {passes:?}, 거친 가장자리 MSAA 1× {single} / 4× {multi}"
        );
    }
    println!(
        "    M54 3D 화질 (AI): viewer3d SSAO 켬 → 물체 주변 {near}픽셀 어두워짐, 빈 바닥 {empty}픽셀 (패스 depth3d → ssao3d → opaque3d) → MSAA 4× 거친 가장자리 {single} → {multi} ({}% 줄어듦)",
        100 - multi * 100 / single.max(1)
    );
    Ok(())
}
