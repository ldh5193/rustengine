//! M35 AI 스모크: swarm 배경 음악(music 버스)의 크기를 버스 명령으로 바꾸고, 효과음이 날 때 덕킹되는지를 `audio_capture` RMS와 `audio_status`로 확인한다.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use crate::m15_smoke::connect;
use crate::mcp_smoke::{KillOnDrop, Mcp, exe, wait_for};
use crate::path_str;

fn rms(mcp: &mut Mcp) -> Result<f64> {
    let heard = mcp.tool("audio_capture", &json!({ "seconds": 0.3 }))?;
    Ok(heard["rms"][0].as_f64().unwrap_or_default())
}

fn bus(status: &Value, name: &str) -> Value {
    status["buses"]
        .as_array()
        .and_then(|b| b.iter().find(|b| b["name"] == name))
        .cloned()
        .unwrap_or(Value::Null)
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "swarm", "-p", "engine_mcp"],
    )?;
    let out = out.join("m35");
    let _ = std::fs::remove_dir_all(&out);
    let info = out.join("remote.json");
    let game = Command::new(exe(root, "swarm"))
        .args([
            "--headless",
            "--remote",
            "0",
            "--remote-info",
            path_str(&info)?,
        ])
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
    let mut mcp = connect(root, &info, "xtask-m35")?;
    mcp.tool("time_pause", &json!({}))?;
    mcp.tool("time_step", &json!({ "frames": 30 }))?;
    let status = mcp.tool("audio_status", &json!({}))?;
    let music = bus(&status, "music");
    let loud = rms(&mut mcp)?;
    if music["voices"] != json!(1) || loud < 0.01 {
        bail!("음악이 music 버스에서 나지 않음: {music}, RMS {loud}");
    }

    mcp.tool("audio_bus", &json!({ "name": "music", "db": -16.0 }))?;
    mcp.tool("time_step", &json!({ "frames": 240 }))?;
    let quiet = rms(&mut mcp)?;
    let ratio = quiet / loud;
    if (ratio - 0.316).abs() > 0.03 {
        bail!("music 버스 -6 → -16 dB면 진폭 0.316배여야 함: {loud} → {quiet} ({ratio})");
    }

    mcp.tool("audio_bus", &json!({ "name": "music", "db": -6.0 }))?;
    mcp.tool(
        "audio_play",
        &json!({ "clip": "audio/hum.wav", "bus": "sfx" }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 6 }))?;
    let during = mcp.tool("audio_status", &json!({}))?;
    mcp.tool("time_step", &json!({ "frames": 90 }))?;
    let after = mcp.tool("audio_status", &json!({}))?;
    mcp.tool("engine_exit", &json!({}))?;
    let _ = game.0.wait();
    let (ducked, released) = (
        bus(&during, "music")["ducked"].clone(),
        bus(&after, "music")["ducked"].clone(),
    );
    if ducked != json!(true)
        || released != json!(false)
        || bus(&during, "sfx")["voices"] != json!(1)
    {
        bail!(
            "덕킹이 어긋남: 효과음 중 {ducked}, 끝난 뒤 {released}, sfx {}",
            bus(&during, "sfx")
        );
    }
    println!(
        "    M35 오디오 믹서 (AI, swarm): music 버스 음악 1개 RMS {loud:.3} → audio_bus -16 dB → {quiet:.3} (진폭 {ratio:.3}배 = -10 dB) → sfx 효과음 동안 music 덕킹 {ducked} → 끝나면 {released}"
    );
    Ok(())
}
