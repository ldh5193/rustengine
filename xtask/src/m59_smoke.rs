//! M59 AI 스모크: viewer3d에서 TAA가 가장자리 계단을 줄이는지(멈춘 화면), 카메라가 돌 때 재투영이 맞아 잔상이 적은지(같은 자세의 AA 없는 화면과 차이) 확인한다.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use crate::m15_smoke::connect;
use crate::mcp_smoke::{KillOnDrop, Mcp, exe, wait_for};
use crate::path_str;

fn shot(mcp: &mut Mcp, path: &Path) -> Result<(usize, Vec<u8>)> {
    let _ = std::fs::remove_file(path);
    mcp.tool("render_screenshot", &json!({ "path": path_str(path)? }))?;
    mcp.tool("time_step", &json!({ "frames": 2 }))?;
    wait_for(path, Duration::from_secs(10))?;
    let (w, px) = crate::m19_smoke::rgba(path)?;
    Ok((w as usize, px))
}

fn luma(px: &[u8]) -> Vec<u32> {
    px.chunks(4)
        .map(|p| (u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2])) / 3)
        .collect()
}

fn hard_edges((width, px): &(usize, Vec<u8>)) -> usize {
    let values = luma(px);
    let w = *width;
    let rows = values.len() / w;
    let mut count = 0;
    for y in 0..rows - 1 {
        for x in 0..w - 1 {
            let c = values[y * w + x];
            if c.abs_diff(values[y * w + x + 1]) > 60 || c.abs_diff(values[(y + 1) * w + x]) > 60 {
                count += 1;
            }
        }
    }
    count
}

/// 평균 밝기 차 (0..255).
fn mean_diff(a: &[u8], b: &[u8]) -> f64 {
    let (la, lb) = (luma(a), luma(b));
    let sum: u64 = la
        .iter()
        .zip(&lb)
        .map(|(x, y)| u64::from(x.abs_diff(*y)))
        .sum();
    #[expect(clippy::cast_precision_loss, reason = "픽셀 수")]
    let mean = sum as f64 / la.len().max(1) as f64;
    mean
}

fn set(mcp: &mut Mcp, component: &str, path: &str, value: Value) -> Result<()> {
    mcp.tool(
        "component_set",
        &json!({ "entity": "Camera", "component": component, "path": path, "value": value }),
    )?;
    Ok(())
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "viewer3d", "-p", "engine_mcp"],
    )?;
    let out = out.join("m59");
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
    let mut mcp = connect(root, &info, "xtask-m59")?;
    mcp.tool("time_pause", &json!({}))?;
    mcp.tool("time_step", &json!({ "frames": 10 }))?;
    set(&mut mcp, "Camera3d", "antialias", json!(false))?;
    mcp.tool("time_step", &json!({ "frames": 2 }))?;
    let plain = shot(&mut mcp, &out.join("plain.png"))?;
    set(&mut mcp, "Camera3d", "taa", json!(true))?;
    mcp.tool("time_step", &json!({ "frames": 20 }))?;
    let graph = mcp.tool("render_graph", &json!({}))?;
    let still = shot(&mut mcp, &out.join("taa_still.png"))?;
    let still_diff = mean_diff(&plain.1, &still.1);

    // 카메라를 열 프레임 동안 돌린 뒤 같은 자세에서 TAA·AA 없음 비교
    let mut yaw = 0.6;
    for _ in 0..10 {
        yaw += 0.03;
        set(&mut mcp, "Orbit", "yaw", json!(yaw))?;
        mcp.tool("time_step", &json!({ "frames": 1 }))?;
    }
    let moving = shot(&mut mcp, &out.join("taa_moving.png"))?;
    set(&mut mcp, "Camera3d", "taa", json!(false))?;
    mcp.tool("time_step", &json!({ "frames": 1 }))?;
    let reference = shot(&mut mcp, &out.join("moving_plain.png"))?;
    mcp.tool("engine_exit", &json!({}))?;
    let _ = child.0.wait();
    let moving_diff = mean_diff(&moving.1, &reference.1);
    let (before, after) = (hard_edges(&plain), hard_edges(&still));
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
