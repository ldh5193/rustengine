//! M19 AI 스모크: MCP로 스프라이트 애니메이션을 재생·확인하고, 시트 핫 리로드와 검사까지.

use std::io::BufReader;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde_json::json;

use crate::m15_smoke::{connect, copy_dir};
use crate::mcp_smoke::{KillOnDrop, Mcp, exe, wait_for};
use crate::path_str;

const WIDTH: u32 = 960;
const HEIGHT: u32 = 540;
const ZOOM: f64 = 3.0;

pub(crate) fn rgba(path: &Path) -> Result<(u32, Vec<u8>)> {
    let file = std::fs::File::open(path).with_context(|| format!("{} 열기", path.display()))?;
    let mut reader = png::Decoder::new(BufReader::new(file)).read_info()?;
    let mut buffer = vec![0; reader.output_buffer_size().context("크기")?];
    let info = reader.next_frame(&mut buffer)?;
    buffer.truncate(info.buffer_size());
    Ok((info.width, buffer))
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "화면 좌표 (0..해상도)"
)]
fn screen(x: f64, y: f64) -> (u32, u32) {
    (
        (f64::from(WIDTH) / 2.0 + x * ZOOM) as u32,
        (f64::from(HEIGHT) / 2.0 - y * ZOOM) as u32,
    )
}

/// 중심 주변 상자 안에서 두 스크린숏의 다른 픽셀 수.
fn changed_pixels(a: &Path, b: &Path, center: (u32, u32), half: u32) -> Result<usize> {
    let (width, a) = rgba(a)?;
    let (_, b) = rgba(b)?;
    let mut count = 0;
    for y in center.1.saturating_sub(half)..center.1 + half {
        for x in center.0.saturating_sub(half)..center.0 + half {
            let i = ((y * width + x) * 4) as usize;
            if a.get(i..i + 4) != b.get(i..i + 4) {
                count += 1;
            }
        }
    }
    Ok(count)
}

fn status(mcp: &mut Mcp) -> Result<(String, u64)> {
    let s = mcp.tool("anim_status", &json!({ "entity": "Player" }))?;
    Ok((
        s["clip"].as_str().unwrap_or_default().to_owned(),
        s["frame"]
            .as_u64()
            .with_context(|| format!("frame 없음: {s}"))?,
    ))
}

fn shot(mcp: &mut Mcp, path: &Path) -> Result<()> {
    let _ = std::fs::remove_file(path);
    mcp.tool("render_screenshot", &json!({ "path": path_str(path)? }))?;
    mcp.tool("time_step", &json!({ "frames": 1 }))?;
    wait_for(path, Duration::from_secs(10))
}

#[expect(clippy::too_many_lines, reason = "시나리오 한 편")]
pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &[
            "build",
            "--quiet",
            "-p",
            "dodge",
            "-p",
            "engine_mcp",
            "-p",
            "engine_cli",
        ],
    )?;
    let out = out.join("m19");
    let _ = std::fs::remove_dir_all(&out);
    let assets = out.join("assets");
    copy_dir(&root.join("assets"), &assets)?;
    let info = out.join("remote.json");
    let game = Command::new(exe(root, "dodge"))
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
        .context("dodge 실행 실패")?;
    let mut game = KillOnDrop(game);
    wait_for(&info, Duration::from_secs(30))?;
    let mut mcp = connect(root, &info, "xtask-m19")?;
    mcp.tool("time_pause", &json!({}))?;

    let clips = mcp.tool("anim_status", &json!({ "entity": "Player" }))?["clips"].clone();
    let names: Vec<&str> = clips.as_array().map_or_else(Vec::new, |c| {
        c.iter().filter_map(|c| c["name"].as_str()).collect()
    });
    if names != ["idle", "thrust", "hit"] {
        bail!("시트 클립이 다름: {clips}");
    }

    mcp.tool("anim_play", &json!({ "entity": "Player", "restart": true }))?;
    mcp.tool("time_step", &json!({ "frames": 1 }))?;
    let first = status(&mut mcp)?;
    let player = mcp.tool("entity_get", &json!({ "entity": "Player" }))?;
    let pos = |axis: &str| {
        player["components"]["Transform"]["translation"][axis]
            .as_f64()
            .unwrap_or(0.0)
    };
    let center = screen(pos("x"), pos("y"));
    let a = out.join("idle0.png");
    shot(&mut mcp, &a)?;
    mcp.tool("time_step", &json!({ "frames": 15 }))?;
    let second = status(&mut mcp)?;
    let b = out.join("idle1.png");
    shot(&mut mcp, &b)?;
    if (first.1, second.1) != (0, 1) {
        bail!("4fps 대기 클립이 0 → 1로 넘어가지 않음: {first:?} → {second:?}");
    }
    let changed = changed_pixels(&a, &b, center, 36)?;
    let ship = crate::m3_smoke::pixel(&b, center.0, center.1)?;
    if !(3..=200).contains(&changed) || ship != [70, 140, 255, 255] {
        bail!("프레임이 바뀐 화면이 아님: 다른 픽셀 {changed}개, 우주선 가운데 {ship:?}");
    }

    mcp.tool("input_key", &json!({ "key": "W", "mode": "Press" }))?;
    mcp.tool("time_step", &json!({ "frames": 1 }))?;
    let thrust = status(&mut mcp)?;
    mcp.tool("input_key", &json!({ "key": "W", "mode": "Release" }))?;
    if thrust != ("thrust".to_owned(), 2) {
        bail!("W를 누르면 thrust 프레임 2여야 함: {thrust:?}");
    }
    let wrong = mcp.request(
        "tools/call",
        &json!({ "name": "anim_play", "arguments": { "entity": "Player", "clip": "jump" } }),
    )?;
    let text = wrong["content"][0]["text"].to_string();
    if wrong["isError"] != true || !text.contains("INVALID_VALUE") || !text.contains("idle") {
        bail!("없는 클립 오류가 다름: {wrong}");
    }

    let sheet = assets.join("images/ship.sheet.ron");
    let original = std::fs::read_to_string(&sheet)?;
    std::fs::write(
        &sheet,
        original.replace("frames: [2, 3], fps: 12.0", "frames: [3, 2], fps: 12.0"),
    )?;
    let started = Instant::now();
    let reloaded = loop {
        mcp.tool("time_step", &json!({ "frames": 1 }))?;
        let s = mcp.tool("anim_status", &json!({ "entity": "Player" }))?;
        if s["clips"][1]["frames"] == json!([3, 2]) {
            break s;
        }
        if started.elapsed() > Duration::from_secs(10) {
            bail!("시트를 고쳤는데 다시 읽지 않음: {s}");
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let reload_secs = started.elapsed().as_secs_f64();

    let check = Command::new(exe(root, "rengine"))
        .args(["asset", "check", path_str(&assets.join("images"))?])
        .args(["--assets", path_str(&assets)?])
        .current_dir(root)
        .output()?;
    if !check.status.success() {
        bail!(
            "rengine asset check 실패:\n{}",
            String::from_utf8_lossy(&check.stdout)
        );
    }

    mcp.tool("engine_exit", &json!({}))?;
    let _ = game.0.wait();
    println!(
        "    M19 스프라이트 애니메이션 (AI): 클립 {names:?} → idle 프레임 0 → 15틱 뒤 1 (우주선 주변 픽셀 {changed}개 바뀜, 가운데 {ship:?} 그대로) → W 누름 = thrust 프레임 2 → 없는 클립 = INVALID_VALUE·클립 목록 힌트 → 시트 수정 {reload_secs:.1}초 뒤 다시 읽음 (thrust {}) → asset check 통과",
        reloaded["clips"][1]["frames"]
    );
    Ok(())
}
