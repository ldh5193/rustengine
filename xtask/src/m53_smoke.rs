//! M53 AI 스모크: 3D FXAA가 가장자리 계단을 줄이는지(viewer3d 스크린숏 켬·끔), 애니메이션 상태 배율(shrine 공격 2배속)을 확인한다.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::json;

use crate::m15_smoke::connect;
use crate::mcp_smoke::{KillOnDrop, Mcp, exe, wait_for};
use crate::path_str;

fn launch(root: &Path, out: &Path, game: &str) -> Result<(KillOnDrop, Mcp)> {
    let info = out.join(format!("{game}.json"));
    let child = Command::new(exe(root, game))
        .args(["--headless", "--offscreen", "--size", "960x540"])
        .args(["--remote", "0", "--remote-info", path_str(&info)?])
        .args(["--log-dir", path_str(&out.join("logs"))?])
        .args(["--journal-dir", path_str(&out.join("journal"))?])
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("{game} 실행 실패"))?;
    let child = KillOnDrop(child);
    wait_for(&info, Duration::from_secs(60))?;
    let mut mcp = connect(root, &info, "xtask-m53")?;
    mcp.tool("time_pause", &json!({}))?;
    mcp.tool("time_step", &json!({ "frames": 10 }))?;
    Ok((child, mcp))
}

/// 가로·세로 이웃과 밝기가 60 넘게 차이 나는 픽셀 수.
fn hard_edges(path: &Path) -> Result<usize> {
    let (width, px) = crate::m19_smoke::rgba(path)?;
    let w = width as usize;
    let h = px.len() / 4 / w;
    let luma = |x: usize, y: usize| {
        let i = (y * w + x) * 4;
        (u32::from(px[i]) + u32::from(px[i + 1]) + u32::from(px[i + 2])) / 3
    };
    let mut count = 0;
    for y in 0..h - 1 {
        for x in 0..w - 1 {
            let c = luma(x, y);
            if c.abs_diff(luma(x + 1, y)) > 60 || c.abs_diff(luma(x, y + 1)) > 60 {
                count += 1;
            }
        }
    }
    Ok(count)
}

fn shot(mcp: &mut Mcp, path: &Path) -> Result<usize> {
    let _ = std::fs::remove_file(path);
    mcp.tool("render_screenshot", &json!({ "path": path_str(path)? }))?;
    mcp.tool("time_step", &json!({ "frames": 2 }))?;
    wait_for(path, Duration::from_secs(10))?;
    hard_edges(path)
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &[
            "build",
            "--quiet",
            "-p",
            "viewer3d",
            "-p",
            "shrine",
            "-p",
            "engine_mcp",
        ],
    )?;
    let out = out.join("m53");
    let _ = std::fs::remove_dir_all(&out);
    let (mut viewer, mut mcp) = launch(root, &out, "viewer3d")?;
    let on = shot(&mut mcp, &out.join("aa_on.png"))?;
    mcp.tool(
        "component_set",
        &json!({ "entity": "Camera", "component": "Camera3d", "path": "antialias", "value": false }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 2 }))?;
    let off = shot(&mut mcp, &out.join("aa_off.png"))?;
    mcp.tool("engine_exit", &json!({}))?;
    let _ = viewer.0.wait();

    let (mut shrine, mut mcp) = launch(root, &out, "shrine")?;
    mcp.tool("input_key", &json!({ "key": "J" }))?;
    mcp.tool("time_step", &json!({ "frames": 16 }))?;
    let anim = mcp.tool("anim3d_status", &json!({ "entity": "PlayerModel" }))?;
    mcp.tool("engine_exit", &json!({}))?;
    let _ = shrine.0.wait();
    let time = anim["time"].as_f64().unwrap_or(f64::NAN);
    if off < on * 2 || anim["state"] != json!("attack") || (time - 16.0 * 2.0 / 60.0).abs() > 0.05 {
        bail!("M53 어긋남: 거친 가장자리 켬 {on} / 끔 {off}, 공격 애니메이션 {anim}");
    }
    println!(
        "    M53 마무리 (AI): viewer3d FXAA 켬 거친 가장자리 픽셀 {on} / 끔 {off} ({}% 줄어듦) → shrine 공격 상태 speed 2.0: 16프레임에 클립 {time:.3}초 (2배속)",
        100 - on * 100 / off.max(1)
    );
    Ok(())
}
