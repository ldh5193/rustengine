//! M54 AI 스모크: SSAO가 물체 접점만 어둡게 하는지(viewer3d 스크린숏 끔·켬, 빈 바닥은 그대로), MSAA 4×가 가장자리 계단을 줄이는지 확인한다.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use crate::m15_smoke::connect;
use crate::mcp_smoke::{KillOnDrop, Mcp, exe, wait_for};
use crate::path_str;

fn gray(path: &Path) -> Result<(usize, Vec<u32>)> {
    let (width, px) = crate::m19_smoke::rgba(path)?;
    let luma = px
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| (u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2])) / 3)
        .collect();
    Ok((width as usize, luma))
}

fn shot(mcp: &mut Mcp, path: &Path) -> Result<(usize, Vec<u32>)> {
    let _ = std::fs::remove_file(path);
    mcp.tool("render_screenshot", &json!({ "path": path_str(path)? }))?;
    mcp.tool("time_step", &json!({ "frames": 2 }))?;
    wait_for(path, Duration::from_secs(10))?;
    gray(path)
}

fn set(mcp: &mut Mcp, entity: &str, component: &str, path: &str, value: Value) -> Result<()> {
    mcp.tool(
        "component_set",
        &json!({ "entity": entity, "component": component, "path": path, "value": value }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 2 }))?;
    Ok(())
}

/// 가로·세로 이웃과 밝기가 60 넘게 차이 나는 픽셀 수.
fn hard_edges((w, luma): &(usize, Vec<u32>)) -> usize {
    let h = luma.len() / w;
    let at = |x: usize, y: usize| luma[y * w + x];
    let mut count = 0;
    for y in 0..h - 1 {
        for x in 0..w - 1 {
            let c = at(x, y);
            if c.abs_diff(at(x + 1, y)) > 60 || c.abs_diff(at(x, y + 1)) > 60 {
                count += 1;
            }
        }
    }
    count
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "viewer3d", "-p", "engine_mcp"],
    )?;
    let out = out.join("m54");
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
    let mut mcp = connect(root, &info, "xtask-m54")?;
    mcp.tool("time_pause", &json!({}))?;
    mcp.tool("time_step", &json!({ "frames": 10 }))?;

    let off = shot(&mut mcp, &out.join("ao_off.png"))?;
    set(
        &mut mcp,
        "Post",
        "PostProcess3d",
        "ambient_occlusion",
        json!(1.0),
    )?;
    let graph = mcp.tool("render_graph", &json!({}))?;
    let on = shot(&mut mcp, &out.join("ao_on.png"))?;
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
    // 물체 무리 주변 / 아무것도 없는 바닥 오른쪽 아래
    let near = darker(280, 680, 220, 440);
    let empty = darker(700, 940, 440, 530);
    let passes: Vec<&str> = graph["passes"].as_array().map_or_else(Vec::new, |p| {
        p.iter().filter_map(|p| p["name"].as_str()).collect()
    });

    set(
        &mut mcp,
        "Post",
        "PostProcess3d",
        "ambient_occlusion",
        json!(0.0),
    )?;
    set(&mut mcp, "Camera", "Camera3d", "antialias", json!(false))?;
    let single = hard_edges(&shot(&mut mcp, &out.join("msaa1.png"))?);
    set(&mut mcp, "Camera", "Camera3d", "msaa", json!(4))?;
    let multi = hard_edges(&shot(&mut mcp, &out.join("msaa4.png"))?);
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
