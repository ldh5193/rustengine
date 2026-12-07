//! M12 AI 스모크: MCP로 배치 병렬 스케줄과 스레드 수에 따른 프로파일을 확인한다.

use std::collections::BTreeSet;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value as Json, json};

use crate::mcp_smoke::{KillOnDrop, Mcp, exe, start_bridge, wait_for};
use crate::path_str;

/// (Update 평균 ms, 시스템 구간이 찍힌 스레드 수)
fn summarize(path: &Path) -> Result<(f64, usize)> {
    let text = std::fs::read_to_string(path).with_context(|| format!("{} 읽기", path.display()))?;
    let trace: Json = serde_json::from_str(&text)?;
    let events = trace["traceEvents"].as_array().context("traceEvents")?;
    let updates: Vec<f64> = events
        .iter()
        .filter(|e| e["cat"] == "stage" && e["name"] == "Update")
        .filter_map(|e| e["dur"].as_f64())
        .collect();
    if updates.is_empty() {
        bail!("Update 구간이 없음: {}", path.display());
    }
    #[expect(clippy::cast_precision_loss, reason = "구간 수")]
    let avg = updates.iter().sum::<f64>() / updates.len() as f64 / 1000.0;
    let threads: BTreeSet<i64> = events
        .iter()
        .filter(|e| e["cat"] == "system")
        .filter_map(|e| e["tid"].as_i64())
        .collect();
    Ok((avg, threads.len()))
}

fn capture(mcp: &mut Mcp, threads: u32, path: &Path) -> Result<(f64, usize)> {
    mcp.tool("jobs_threads", &json!({ "threads": threads }))?;
    mcp.tool("time_step", &json!({ "frames": 5 }))?;
    mcp.tool(
        "profile_capture",
        &json!({ "frames": 30, "path": path_str(path)? }),
    )?;
    // 캡처가 끝난 뒤 실행되는 명령으로 기다린다.
    mcp.tool("stats_frame", &json!({}))?;
    wait_for(path, Duration::from_secs(60))?;
    summarize(path)
}

/// (병렬 배치 수, integrate가 나뉜 이유)
fn schedule(mcp: &mut Mcp) -> Result<(u64, String)> {
    let schedule = mcp.tool("stats_schedule", &json!({ "stage": "Update" }))?;
    let batches = schedule["stages"][0]["batches"]
        .as_array()
        .context("batches")?;
    let short = |s: &Json| {
        s["name"]
            .as_str()
            .unwrap_or("")
            .rsplit("::")
            .next()
            .unwrap_or("")
            .to_owned()
    };
    let groups: Vec<Vec<String>> = batches
        .iter()
        .map(|b| {
            b["systems"]
                .as_array()
                .map_or_else(Vec::new, |s| s.iter().map(short).collect())
        })
        .collect();
    let together = |a: &str, b: &str| {
        groups
            .iter()
            .any(|g| g.iter().any(|x| x == a) && g.iter().any(|x| x == b))
    };
    if !together("steer", "diffuse_heat") || !together("integrate", "tint") {
        bail!("배치가 예상과 다름: {groups:?}");
    }
    let reason = batches
        .iter()
        .find(|b| {
            b["systems"][0]["name"]
                .as_str()
                .is_some_and(|n| n.ends_with("integrate"))
        })
        .and_then(|b| b["split_reason"].as_str())
        .unwrap_or("")
        .to_owned();
    if !reason.contains("steer") {
        bail!("integrate가 나뉜 이유에 steer가 있어야 함: {reason}");
    }
    Ok((schedule["parallel_batches"].as_u64().unwrap_or(0), reason))
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "crowd", "-p", "engine_mcp"],
    )?;
    let out = out.join("m12");
    let _ = std::fs::remove_dir_all(&out);
    let info = out.join("remote.json");
    let game = Command::new(exe(root, "crowd"))
        .args(["--headless", "--agents", "20000"])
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
                 "clientInfo": { "name": "xtask-m12", "version": "0" } }),
    )?;
    mcp.notify("notifications/initialized")?;
    mcp.tool("time_pause", &json!({}))?;
    mcp.tool("time_step", &json!({ "frames": 10 }))?;

    let (parallel, reason) = schedule(&mut mcp)?;
    let (one_ms, one_threads) = capture(&mut mcp, 1, &out.join("threads-1.json"))?;
    let (many_ms, many_threads) = capture(&mut mcp, 0, &out.join("threads-all.json"))?;
    if one_threads != 1 {
        bail!("--threads 1인데 시스템이 {one_threads}개 스레드에서 돎");
    }
    if many_threads < 2 {
        bail!("워커 트랙이 여러 개여야 함: {many_threads}");
    }
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    let speedup = one_ms / many_ms.max(1e-6);
    if cores >= 4 && speedup < 1.5 {
        bail!(
            "코어 {cores}개에서 Update가 1.5배 이상 빨라져야 함: {one_ms:.2} ms → {many_ms:.2} ms"
        );
    }

    mcp.tool("engine_exit", &json!({}))?;
    let status = game.0.wait()?;
    if !status.success() {
        bail!("crowd 종료 상태 {status}");
    }
    println!(
        "    M12 잡 시스템 (AI): 병렬 배치 {parallel}개 (integrate 분리 이유: {reason}) → Update 평균 1 스레드 {one_ms:.2} ms → {cores}코어 {many_ms:.2} ms ({speedup:.1}배, 시스템 트랙 {many_threads}개)"
    );
    Ok(())
}
