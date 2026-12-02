//! M23 AI 스모크: 길찾기 에이전트가 벽을 돌아 목표에 닿고, 디버그 선이 스크린숏에 보이는지 확인한다.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::json;

use crate::m15_smoke::connect;
use crate::mcp_smoke::{KillOnDrop, Mcp, exe, wait_for};
use crate::path_str;

fn status(mcp: &mut Mcp) -> Result<String> {
    Ok(
        mcp.tool("nav_status", &json!({ "entity": "Seeker" }))?["agents"][0]["status"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
    )
}

/// 풀 바닥(화면 y 470~) 위쪽의 초록(길) 픽셀 수.
fn green(path: &Path) -> Result<usize> {
    let (width, rgba) = crate::m19_smoke::rgba(path)?;
    let above = (width as usize) * 470;
    Ok(rgba
        .as_chunks::<4>()
        .0
        .iter()
        .take(above)
        .filter(|&&[r, g, b, _]| g > 150 && g > r.saturating_add(50) && g > b.saturating_add(30))
        .count())
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "tiles", "-p", "engine_mcp"],
    )?;
    let out = out.join("m23");
    let _ = std::fs::remove_dir_all(&out);
    let info = out.join("remote.json");
    let game = Command::new(exe(root, "tiles"))
        .args(["--headless", "--offscreen", "--size", "960x540"])
        .args(["--remote", "0", "--remote-info", path_str(&info)?])
        .args(["--log-dir", path_str(&out.join("logs"))?])
        .args(["--journal-dir", path_str(&out.join("journal"))?])
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("tiles 실행 실패")?;
    let mut game = KillOnDrop(game);
    wait_for(&info, Duration::from_secs(30))?;
    let mut mcp = connect(root, &info, "xtask-m23")?;
    mcp.tool("time_pause", &json!({}))?;

    let path = mcp.tool(
        "nav_path",
        &json!({ "x0": -60.0, "y0": -46.0, "x1": 60.0, "y1": -46.0 }),
    )?;
    let points = path["points"].as_array().map_or(0, Vec::len);
    if path["found"] != true || points < 3 {
        bail!("발판을 돌아가는 길이 아님: {path}");
    }
    mcp.tool("nav_debug", &json!({ "on": true }))?;
    mcp.tool("time_step", &json!({ "frames": 1 }))?;
    let shot = out.join("debug.png");
    mcp.tool("render_screenshot", &json!({ "path": path_str(&shot)? }))?;
    mcp.tool("time_step", &json!({ "frames": 1 }))?;
    wait_for(&shot, Duration::from_secs(10))?;
    let lit = green(&shot)?;
    let moving = status(&mut mcp)?;
    if lit < 50 || moving != "moving" {
        bail!("길 디버그 선이 안 보이거나 움직이지 않음: 초록 {lit}, 상태 {moving}");
    }

    let mut frames = 0;
    while status(&mut mcp)? != "arrived" {
        mcp.tool("time_step", &json!({ "frames": 30 }))?;
        frames += 30;
        if frames > 900 {
            bail!("15초 안에 도착하지 않음");
        }
    }
    let at = mcp.tool("entity_get", &json!({ "entity": "Seeker" }))?["components"]["Transform"]
        ["translation"]
        .clone();
    let catalog = mcp.tool("graph_catalog", &json!({ "domain": "behavior_tree" }))?;
    if !catalog.to_string().contains("MoveToPath") {
        bail!("비헤이비어 트리 카탈로그에 MoveToPath가 없음");
    }

    mcp.tool("engine_exit", &json!({}))?;
    let _ = game.0.wait();
    println!(
        "    M23 길찾기 (AI): nav_path 점 {}개·길이 {:.1} → nav_debug 초록 픽셀 {lit} → {frames}틱 안에 arrived at ({:.1}, {:.1}) → 카탈로그 MoveToPath",
        points,
        path["length"].as_f64().unwrap_or_default(),
        at["x"].as_f64().unwrap_or_default(),
        at["y"].as_f64().unwrap_or_default()
    );
    Ok(())
}
