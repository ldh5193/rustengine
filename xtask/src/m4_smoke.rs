//! M4 AI 스모크: 텍스처를 옮겨도 씬 참조가 유지되고, 핫 리로드와 `rengine asset check --fix`가 동작한다.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::json;

use crate::m3_smoke::pixel;
use crate::mcp_smoke::exe;
use crate::path_str;
use crate::smoke_util::{SCREEN_ZOOM, copy_dir, launch_running, screen};

const WIDTH: u32 = 1280;
const HEIGHT: u32 = 720;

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
    let _ = std::fs::remove_dir_all(&out);
    let assets = out.join("assets");
    copy_dir(&root.join("assets"), &assets)?;
    std::fs::create_dir_all(assets.join("images/hero"))?;
    std::fs::rename(
        assets.join("images/ship.png"),
        assets.join("images/hero/ship_v2.png"),
    )?;
    std::fs::rename(
        assets.join("images/ship.png.meta"),
        assets.join("images/hero/ship_v2.png.meta"),
    )?;

    let (mut game, mut mcp) = launch_running(
        root,
        &out,
        "dodge",
        "xtask-m4",
        &["--headless", "--offscreen", "--assets", path_str(&assets)?],
    )?;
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
    let ship_px = screen(
        (WIDTH, HEIGHT),
        SCREEN_ZOOM,
        pos(&player, "x"),
        pos(&player, "y"),
    );
    let slime_px = screen(
        (WIDTH, HEIGHT),
        SCREEN_ZOOM,
        pos(&slime, "x"),
        pos(&slime, "y"),
    );

    std::fs::copy(
        assets.join("images/coin.png"),
        assets.join("images/slime.png"),
    )?;
    std::thread::sleep(Duration::from_millis(1200));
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

    rengine_fix(root, &assets, &out.with_file_name("dodge.schema.json"))
}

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
