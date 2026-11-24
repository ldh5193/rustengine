//! M4 완료 기준을 그대로 자동화한 스모크 테스트: "텍스처 이름을 바꿔도 씬 참조가 유지된다" + 핫 리로드.
//!
//! ```text
//! ① 에셋 폴더 사본에서 images/ship.png(+.meta)를 도구 없이 images/hero/ship_v2.png로 옮긴다 (탐색기에서 이름 바꾸기)
//! ② dodge를 그 사본으로 띄운다 → 스크린숏의 우주선 자리가 우주선 파란색 (UID로 찾음), 로그에 "경로가 바뀌었습니다"
//! ③ 실행 중에 slime.png를 동전 그림으로 덮어쓴다 → 슬라임 자리가 노란색 (핫 리로드)
//! ④ 종료 후 rengine asset check → 낡은 경로 보고(실패) → --fix → 다시 검사 통과, 씬에 새 경로
//! ```

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::json;

use crate::m3_smoke::pixel;
use crate::mcp_smoke::{KillOnDrop, exe, start_bridge, wait_for};
use crate::path_str;

const WIDTH: u32 = 1280;
const HEIGHT: u32 = 720;

fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

/// 월드 좌표 → 화면 픽셀 (카메라 원점, 확대 3).
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "화면 좌표 (0..해상도)"
)]
fn screen(x: f64, y: f64) -> (u32, u32) {
    (
        (f64::from(WIDTH) / 2.0 + x * 3.0) as u32,
        (f64::from(HEIGHT) / 2.0 - y * 3.0) as u32,
    )
}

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
    let out = out.join("m4");
    let assets = out.join("assets");
    copy_dir(&root.join("assets"), &assets)?;
    // ① 도구 없이 옮기기 (.meta도 같이 — 탐색기에서 두 파일을 함께 옮긴 상황)
    std::fs::create_dir_all(assets.join("images/hero"))?;
    std::fs::rename(
        assets.join("images/ship.png"),
        assets.join("images/hero/ship_v2.png"),
    )?;
    std::fs::rename(
        assets.join("images/ship.png.meta"),
        assets.join("images/hero/ship_v2.png.meta"),
    )?;

    // ② 그 사본으로 실행
    let info = out.join("remote.json");
    let game = Command::new(exe(root, "dodge"))
        .args(["--headless", "--offscreen", "--remote", "0"])
        .args(["--assets", path_str(&assets)?])
        .args(["--remote-info", path_str(&info)?])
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
    let mut mcp = start_bridge(root, &info)?;
    mcp.request(
        "initialize",
        &json!({ "protocolVersion": "2025-06-18", "capabilities": {},
                 "clientInfo": { "name": "xtask-m4", "version": "0" } }),
    )?;
    mcp.notify("notifications/initialized")?;
    mcp.request("tools/list", &json!({}))?;
    mcp.tool("time_pause", &json!({}))?;
    let shot1 = out.join("renamed.png");
    mcp.tool("render_screenshot", &json!({ "path": path_str(&shot1)? }))?;
    let warned = mcp.tool("log_tail", &json!({ "contains": "경로가 바뀌었습니다" }))?;
    let player = mcp.tool("entity_get", &json!({ "entity": "Player" }))?;
    let slime = mcp.tool("entity_get", &json!({ "entity": "Slime A" }))?;
    let pos = |e: &serde_json::Value, axis: &str| {
        e["components"]["Transform"]["translation"][axis]
            .as_f64()
            .unwrap_or(0.0)
    };
    let ship_px = screen(pos(&player, "x"), pos(&player, "y"));
    let slime_px = screen(pos(&slime, "x"), pos(&slime, "y"));

    // ③ 핫 리로드: 실행 중에 슬라임 그림을 동전 그림으로 덮어쓴다
    std::fs::copy(
        assets.join("images/coin.png"),
        assets.join("images/slime.png"),
    )?;
    std::thread::sleep(Duration::from_millis(1200)); // 감시 주기 0.3초 + 여유
    let shot2 = out.join("reloaded.png");
    mcp.tool("render_screenshot", &json!({ "path": path_str(&shot2)? }))?;
    let reloaded = mcp.tool("log_tail", &json!({ "contains": "핫 리로드" }))?;
    mcp.tool("engine_exit", &json!({}))?;
    let status = game.0.wait()?;

    let ship = pixel(&shot1, ship_px.0, ship_px.1)?;
    let before = pixel(&shot1, slime_px.0, slime_px.1)?;
    let after = pixel(&shot2, slime_px.0, slime_px.1)?;
    if !status.success() {
        bail!("dodge 종료 상태 {status}");
    }
    if ship != [70, 140, 255, 255] {
        bail!("이름을 바꾼 우주선이 그려지지 않음: {ship_px:?} 픽셀 {ship:?}");
    }
    if warned["count"].as_u64().unwrap_or(0) == 0 {
        bail!("경로 변경 경고가 없음");
    }
    if before != [80, 220, 120, 255] || after != [255, 210, 80, 255] {
        bail!("핫 리로드 전후 픽셀이 예상과 다름: {before:?} → {after:?} (로그 {reloaded})");
    }
    println!(
        "    M4 이름 바꾸기: images/ship.png → images/hero/ship_v2.png (도구 없이) → UID로 찾아 그림 {ship:?}, 경로 변경 경고 {}건",
        warned["count"]
    );
    println!("    M4 핫 리로드: 실행 중 slime.png 덮어쓰기 → 슬라임 자리 {before:?} → {after:?}");

    // ④ rengine: 낡은 경로를 찾고 고친다 (스키마는 ②보다 먼저 스모크가 만든 dodge 것)
    rengine_fix(root, &assets, &out.with_file_name("dodge.schema.json"))
}

/// `rengine asset check`가 낡은 경로를 보고하고, `--fix`로 고치고, 다시 통과하는지.
fn rengine_fix(root: &Path, assets: &Path, schema: &Path) -> Result<()> {
    let rengine = |extra: &[&str]| -> Result<std::process::Output> {
        Command::new(exe(root, "rengine"))
            .args([
                "asset",
                "check",
                path_str(&assets.join("scenes/dodge.scene.ron"))?,
            ])
            .args(["--assets", path_str(assets)?])
            .args(["--schema", path_str(schema)?])
            .args(extra)
            .current_dir(root)
            .output()
            .context("rengine 실행 실패")
    };
    let first = rengine(&[])?;
    let fixed = rengine(&["--fix"])?;
    let again = rengine(&[])?;
    let scene = std::fs::read_to_string(assets.join("scenes/dodge.scene.ron"))?;
    if first.status.success()
        || !fixed.status.success()
        || !again.status.success()
        || !scene.contains("images/hero/ship_v2.png")
    {
        bail!(
            "rengine 검사·수정이 예상과 다름:\n{}\n{}\n{}",
            String::from_utf8_lossy(&first.stdout),
            String::from_utf8_lossy(&fixed.stdout),
            String::from_utf8_lossy(&again.stdout)
        );
    }
    println!("    M4 rengine: 낡은 경로 1건 보고 → --fix → 씬 경로 갱신, 다시 검사 통과");
    Ok(())
}
