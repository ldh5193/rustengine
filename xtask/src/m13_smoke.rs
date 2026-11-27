//! M13 AI 쪽 확인: AI가 MCP로 렌더 스레드를 켜고 끄며 프로파일러로 비교한다.
//!
//! ```text
//! crowd --headless --offscreen --remote 0  ◄── engine_mcp ◄── 이 테스트 (= AI 에이전트)
//!   ① 끔: profile_capture 60프레임 → 프레임 평균 시간, render 트랙 없음 → 스크린숏
//!   ② render_pipeline {"enabled": true} → profile_capture → 프레임 평균이 줄었다, render 트랙이 있다
//!      stats_frame: rendered_frame = 게임 프레임 - 1 (한 프레임 앞서 감)
//!   ③ 켠 상태 스크린숏 = 끈 상태 스크린숏 (픽셀 동일, 시간 멈춤)
//!   ④ 다시 끄고 켜기 → 렌더러가 그대로 (GPU 다시 초기화 없음 = 로그에 "GPU 어댑터" 한 번)
//! ```

use std::io::BufReader;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value as Json, json};

use crate::mcp_smoke::{KillOnDrop, Mcp, exe, start_bridge, wait_for};
use crate::path_str;

/// 트레이스에서 render 트랙의 tid (`engine_app::stats::RENDER_THREAD + 1`).
const RENDER_TID: i64 = 999;

fn rgba(path: &Path) -> Result<Vec<u8>> {
    let file = std::fs::File::open(path).with_context(|| format!("{} 열기", path.display()))?;
    let mut reader = png::Decoder::new(BufReader::new(file)).read_info()?;
    let mut buffer = vec![0; reader.output_buffer_size().context("크기")?];
    reader.next_frame(&mut buffer)?;
    Ok(buffer)
}

/// (프레임 평균 ms, render 트랙 구간 수, render 트랙 평균 ms)
fn summarize(path: &Path) -> Result<(f64, usize, f64)> {
    let text = std::fs::read_to_string(path).with_context(|| format!("{} 읽기", path.display()))?;
    let trace: Json = serde_json::from_str(&text)?;
    let events = trace["traceEvents"].as_array().context("traceEvents")?;
    let average = |durations: &[f64]| {
        #[expect(clippy::cast_precision_loss, reason = "구간 수")]
        let n = durations.len().max(1) as f64;
        durations.iter().sum::<f64>() / n / 1000.0
    };
    let frames: Vec<f64> = events
        .iter()
        .filter(|e| e["cat"] == "frame")
        .filter_map(|e| e["dur"].as_f64())
        .collect();
    let render: Vec<f64> = events
        .iter()
        .filter(|e| e["tid"].as_i64() == Some(RENDER_TID) && e["ph"] == "X")
        .filter_map(|e| e["dur"].as_f64())
        .collect();
    if frames.is_empty() {
        bail!("프레임 구간이 없음: {}", path.display());
    }
    Ok((average(&frames), render.len(), average(&render)))
}

fn capture(mcp: &mut Mcp, path: &Path) -> Result<(f64, usize, f64)> {
    mcp.tool(
        "profile_capture",
        &json!({ "frames": 60, "path": path_str(path)? }),
    )?;
    mcp.tool("stats_frame", &json!({}))?;
    wait_for(path, Duration::from_secs(60))?;
    summarize(path)
}

fn shot(mcp: &mut Mcp, path: &Path) -> Result<Vec<u8>> {
    let _ = std::fs::remove_file(path);
    mcp.tool("render_screenshot", &json!({ "path": path_str(path)? }))?;
    // 다음 명령은 파일이 써진 뒤 실행된다 (켜져 있으면 한 프레임 더). time_step은 멈춘 시간도 진행시키므로 쓰지 않는다.
    mcp.tool("stats_frame", &json!({}))?;
    wait_for(path, Duration::from_secs(10))?;
    rgba(path)
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "crowd", "-p", "engine_mcp"],
    )?;
    let out = out.join("m13");
    let info = out.join("remote.json");
    let game = Command::new(exe(root, "crowd"))
        .args(["--headless", "--offscreen", "--size", "1280x720"])
        .args(["--agents", "20000"])
        .args(["--remote", "0", "--remote-info", path_str(&info)?])
        .args(["--log-dir", path_str(&out.join("logs"))?])
        .args(["--journal-dir", path_str(&out.join("journal"))?])
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("crowd 실행 실패")?;
    let mut game = KillOnDrop(game);
    wait_for(&info, Duration::from_secs(30))?;
    let mut mcp = start_bridge(root, &info)?;
    mcp.request(
        "initialize",
        &json!({ "protocolVersion": "2025-06-18", "capabilities": {},
                 "clientInfo": { "name": "xtask-m13", "version": "0" } }),
    )?;
    mcp.notify("notifications/initialized")?;
    mcp.tool("time_step", &json!({ "frames": 30 }))?;
    // 멈추면 장면이 그대로라 켠/끈 스크린숏을 비교할 수 있다 (시스템은 계속 돌아 비용은 같다).
    mcp.tool("time_pause", &json!({}))?;

    // ① 끔
    let (off_ms, off_render, _) = capture(&mut mcp, &out.join("off.json"))?;
    if off_render != 0 {
        bail!("끈 상태인데 render 트랙이 있음");
    }
    let off_shot = shot(&mut mcp, &out.join("off.png"))?;

    // ② 켬
    mcp.tool("render_pipeline", &json!({ "enabled": true }))?;
    let (on_ms, on_render, render_ms) = capture(&mut mcp, &out.join("on.json"))?;
    if on_render < 30 {
        bail!("render 트랙 구간이 모자람: {on_render}");
    }
    let frame_stats = mcp.tool("stats_frame", &json!({}))?;
    let lag = frame_stats["last_frame"].as_u64().unwrap_or(0)
        - frame_stats["rendered_frame"].as_u64().unwrap_or(0);
    if lag != 1 {
        bail!("렌더는 게임보다 정확히 한 프레임 뒤여야 함: {frame_stats}");
    }
    if on_ms >= off_ms {
        bail!("켜면 프레임이 빨라져야 함: 끔 {off_ms:.2} ms, 켬 {on_ms:.2} ms");
    }

    // ③ 화면 동일
    let on_shot = shot(&mut mcp, &out.join("on.png"))?;
    if off_shot != on_shot {
        bail!("켠 화면과 끈 화면이 다름");
    }

    // ④ 끄고 켜기
    for enabled in [false, true, false] {
        mcp.tool("render_pipeline", &json!({ "enabled": enabled }))?;
        mcp.tool("stats_frame", &json!({}))?;
    }
    let again = shot(&mut mcp, &out.join("again.png"))?;
    if again != off_shot {
        bail!("켜고 끈 뒤 화면이 다름");
    }

    mcp.tool("engine_exit", &json!({}))?;
    let status = game.0.wait()?;
    if !status.success() {
        bail!("crowd 종료 상태 {status}");
    }
    println!(
        "    M13 렌더 스레드 (AI): 프레임 평균 끔 {off_ms:.2} ms → 켬 {on_ms:.2} ms ({:.0}% 감소, 렌더 스레드 {render_ms:.2} ms/프레임 겹쳐 돎) → rendered_frame = 게임 프레임 - 1 → 켠/끈/전환 후 스크린숏 픽셀 동일",
        (1.0 - on_ms / off_ms) * 100.0
    );
    Ok(())
}
