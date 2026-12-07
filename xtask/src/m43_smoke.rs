//! M43 AI 스모크: dodge를 ship + 에셋 묶음으로 패키징해 원격 제어 없이 묶음만으로 도는지, 터치 탭으로 타이틀 버튼을 누르는지 확인한다.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::json;

use crate::m15_smoke::connect;
use crate::mcp_smoke::{KillOnDrop, exe, wait_for};
use crate::path_str;

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &[
            "build",
            "--quiet",
            "-p",
            "engine_cli",
            "-p",
            "dodge",
            "-p",
            "engine_mcp",
        ],
    )?;
    let out = out.join("m43");
    let _ = std::fs::remove_dir_all(&out);
    let dist = out.join("dist");
    let package = Command::new(exe(root, "rengine"))
        .args([
            "package", "dodge", "--debug", "--no-zip", "--ship", "--pak", "--frames", "30",
        ])
        .args(["--out", path_str(&dist)?])
        .current_dir(root)
        .output()
        .context("rengine package 실행 실패")?;
    let game_dir = dist.join("dodge");
    let pak = game_dir.join("assets.pak");
    if !package.status.success() || !pak.is_file() || game_dir.join("assets").exists() {
        bail!(
            "ship·묶음 패키지 실패: {}\n{}",
            String::from_utf8_lossy(&package.stdout),
            String::from_utf8_lossy(&package.stderr)
        );
    }
    run_ship(&game_dir, &out)?;
    let pak_kb = std::fs::metadata(&pak).map_or(0, |m| m.len() / 1024);

    let info = out.join("remote.json");
    let game = Command::new(exe(root, "dodge"))
        .args([
            "--headless",
            "--title",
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
        .context("dodge 실행 실패")?;
    let mut game = KillOnDrop(game);
    wait_for(&info, Duration::from_secs(30))?;
    let mut mcp = connect(root, &info, "xtask-m43")?;
    mcp.tool("time_pause", &json!({}))?;
    mcp.tool("time_step", &json!({ "frames": 3 }))?;
    let tree = mcp.tool("ui_tree", &json!({}))?;
    let rect = tree["nodes"]
        .as_array()
        .and_then(|n| n.iter().find(|n| n["key"] == "title/start"))
        .map_or_else(serde_json::Value::default, |n| n["rect"].clone());
    let r = |i: usize| rect[i].as_f64().unwrap_or_default();
    let (x, y) = (r(0) + r(2) / 2.0, r(1) + r(3) / 2.0);
    mcp.tool("input_touch", &json!({ "x": x, "y": y, "phase": "Start" }))?;
    mcp.tool("time_step", &json!({ "frames": 1 }))?;
    let touching = mcp.tool("input_state", &json!({}))?["touches"].clone();
    mcp.tool("input_touch", &json!({ "x": x, "y": y, "phase": "End" }))?;
    mcp.tool("time_step", &json!({ "frames": 2 }))?;
    let state = mcp.tool("state_get", &json!({}))?["current"].clone();
    mcp.tool("engine_exit", &json!({}))?;
    let _ = game.0.wait();
    if state != json!("play") || touching.as_array().map_or(0, Vec::len) != 1 {
        bail!("터치 탭이 버튼을 누르지 않음: 상태 {state}, 터치 {touching}");
    }
    println!(
        "    M43 출시 구성 (AI): rengine package dodge --ship --pak → assets.pak {pak_kb} KB (폴더 없음) → 묶음만으로 30프레임, --remote 무시(포트 없음) → 개발 빌드 타이틀에서 input_touch 닿기 → 손가락 1개 → 떼기 → 상태 {state}"
    );
    Ok(())
}

/// 묶음 폴더의 ship 실행 파일을 `--remote`와 함께 돌려 원격 제어가 없고 묶음에서 읽는지 본다.
fn run_ship(game_dir: &Path, out: &Path) -> Result<()> {
    let info = out.join("ship-remote.json");
    let logs = out.join("ship-logs");
    let ship = Command::new(game_dir.join(format!("dodge{}", std::env::consts::EXE_SUFFIX)))
        .args([
            "--headless",
            "--frames",
            "30",
            "--remote",
            "0",
            "--remote-info",
            path_str(&info)?,
        ])
        .args(["--log-dir", path_str(&logs)?])
        .current_dir(game_dir)
        .output()
        .context("ship 실행 실패")?;
    let log = std::fs::read_dir(&logs)
        .ok()
        .and_then(|mut d| d.next())
        .and_then(Result::ok)
        .and_then(|e| std::fs::read_to_string(e.path()).ok())
        .unwrap_or_default();
    if !ship.status.success()
        || info.exists()
        || !log.contains("원격 제어가 없어")
        || !log.contains("에셋 묶음")
    {
        bail!(
            "ship 실행이 어긋남: 종료 {:?}, 원격 정보 파일 {}, 로그 {log}",
            ship.status.code(),
            info.exists()
        );
    }
    Ok(())
}
