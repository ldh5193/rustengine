//! M53 AI 스모크: 3D FXAA가 가장자리 계단을 줄이는지(viewer3d 스크린숏 켬·끔), 애니메이션 상태 배율(shrine 공격 2배속)을 확인한다.

use std::path::Path;

use anyhow::{Result, bail};
use serde_json::json;

use crate::mcp_smoke::{KillOnDrop, Mcp};
use crate::smoke_util::{Remote, game, gray, hard_edges, shot, spawn_remote};

fn start(root: &Path, out: &Path, name: &str) -> Result<(KillOnDrop, Mcp)> {
    let mut command = game(root, name);
    command.args(["--headless", "--offscreen", "--size", "960x540"]);
    let info = format!("{name}.json");
    let remote = Remote {
        info: &info,
        ..Remote::new("xtask-m53")
    };
    let (child, mut mcp) = spawn_remote(&mut command, root, out, &remote)?;
    mcp.tool("time_pause", &json!({}))?;
    mcp.tool("time_step", &json!({ "frames": 10 }))?;
    Ok((child, mcp))
}

/// 스크린숏의 날카로운 경계 픽셀 수.
fn edges(mcp: &mut Mcp, path: &Path) -> Result<usize> {
    let (width, pixels) = shot(mcp, path, 2)?;
    Ok(hard_edges(width as usize, &gray(&pixels)))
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
    let (mut viewer, mut mcp) = start(root, &out, "viewer3d")?;
    let on = edges(&mut mcp, &out.join("aa_on.png"))?;
    mcp.tool(
        "component_set",
        &json!({ "entity": "Camera", "component": "Camera3d", "path": "antialias", "value": false }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 2 }))?;
    let off = edges(&mut mcp, &out.join("aa_off.png"))?;
    mcp.tool("engine_exit", &json!({}))?;
    let _ = viewer.0.wait();

    let (mut shrine, mut mcp) = start(root, &out, "shrine")?;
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
