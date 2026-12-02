//! M21 AI 스모크: MCP로 파티클을 놓고 스크린숏·집계로 보고, 효과 파일을 고쳐 다시 읽히는지 확인한다.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde_json::{Value as Json, json};

use crate::m15_smoke::{connect, copy_dir};
use crate::mcp_smoke::{KillOnDrop, Mcp, exe, wait_for};
use crate::path_str;

const WIDTH: u32 = 960;
const HEIGHT: u32 = 540;

fn shot(mcp: &mut Mcp, path: &Path) -> Result<()> {
    let _ = std::fs::remove_file(path);
    mcp.tool("render_screenshot", &json!({ "path": path_str(path)? }))?;
    mcp.tool("stats_frame", &json!({}))?;
    wait_for(path, Duration::from_secs(10))
}

/// 화면 가운데 (월드 (60, 60)) 주변 상자에서 밝은 노란 픽셀 수.
fn sparks(path: &Path) -> Result<usize> {
    let (width, rgba) = crate::m19_smoke::rgba(path)?;
    let (cx, cy) = (WIDTH / 2 + 120, HEIGHT / 2 - 120);
    let mut count = 0;
    for y in cy - 60..cy + 60 {
        for x in cx - 60..cx + 60 {
            let i = ((y * width + x) * 4) as usize;
            if let Some(&[r, g, b, _]) = rgba
                .get(i..i + 4)
                .and_then(|p| <&[u8; 4]>::try_from(p).ok())
                && r > 200
                && g > 120
                && b < 140
            {
                count += 1;
            }
        }
    }
    Ok(count)
}

fn alive(mcp: &mut Mcp, entity: &Json) -> Result<Option<u64>> {
    let stats = mcp.tool("particle_stats", &json!({}))?;
    Ok(stats["emitters"]
        .as_array()
        .and_then(|e| e.iter().find(|e| e["entity"] == *entity))
        .and_then(|e| e["alive"].as_u64()))
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "swarm", "-p", "engine_mcp"],
    )?;
    let out = out.join("m21");
    let _ = std::fs::remove_dir_all(&out);
    let assets = out.join("assets");
    copy_dir(&root.join("assets"), &assets)?;
    let info = out.join("remote.json");
    let game = Command::new(exe(root, "swarm"))
        .args(["--headless", "--offscreen"])
        .args(["--size", &format!("{WIDTH}x{HEIGHT}")])
        .args(["--assets", path_str(&assets)?])
        .args(["--remote", "0", "--remote-info", path_str(&info)?])
        .args(["--log-dir", path_str(&out.join("logs"))?])
        .args(["--journal-dir", path_str(&out.join("journal"))?])
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("swarm 실행 실패")?;
    let mut game = KillOnDrop(game);
    wait_for(&info, Duration::from_secs(30))?;
    let mut mcp = connect(root, &info, "xtask-m21")?;
    mcp.tool("time_pause", &json!({}))?;

    let before = out.join("before.png");
    shot(&mut mcp, &before)?;
    let effect = "effects/kill.particle.ron";
    let spawned = mcp.tool(
        "particle_spawn",
        &json!({ "effect": effect, "x": 60.0, "y": 60.0 }),
    )?;
    let entity = spawned["entity"].clone();
    mcp.tool("time_step", &json!({ "frames": 3 }))?;
    let burst = alive(&mut mcp, &entity)?;
    let during = out.join("burst.png");
    shot(&mut mcp, &during)?;
    let (lit_before, lit) = (sparks(&before)?, sparks(&during)?);
    if burst != Some(24) || lit < lit_before + 20 {
        bail!("파티클이 보이지 않음: 입자 {burst:?}, 노란 픽셀 {lit_before} → {lit}");
    }
    mcp.tool("time_step", &json!({ "frames": 60 }))?;
    let gone = alive(&mut mcp, &entity)?;
    if gone.is_some() {
        bail!("1초 뒤에도 이미터가 남음: {gone:?}");
    }

    let file = assets.join(effect);
    let text = std::fs::read_to_string(&file)?;
    std::fs::write(&file, text.replace("burst: 24", "burst: 40"))?;
    let started = Instant::now();
    let reloaded = loop {
        let again = mcp.tool(
            "particle_spawn",
            &json!({ "effect": effect, "x": 60.0, "y": 60.0 }),
        )?;
        mcp.tool("time_step", &json!({ "frames": 2 }))?;
        let count = alive(&mut mcp, &again["entity"])?;
        if count == Some(40) {
            break started.elapsed().as_secs_f64();
        }
        if started.elapsed() > Duration::from_secs(10) {
            bail!("효과 파일을 고쳤는데 다시 읽지 않음: {count:?}");
        }
        mcp.tool("time_step", &json!({ "frames": 60 }))?;
        std::thread::sleep(Duration::from_millis(200));
    };
    let stats = mcp.tool("particle_stats", &json!({}))?;

    mcp.tool("engine_exit", &json!({}))?;
    let _ = game.0.wait();
    println!(
        "    M21 파티클 (AI): particle_spawn → 3틱 뒤 입자 24개·노란 픽셀 {lit_before} → {lit} → 1초 뒤 이미터 지워짐 → burst 24 → 40 고침 {reloaded:.1}초 뒤 반영 (시뮬레이션 {} µs)",
        stats["micros"]
    );
    Ok(())
}
