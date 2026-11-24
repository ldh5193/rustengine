//! M7 완료 기준의 AI 쪽 확인: AI가 MCP로 물리 샌드박스를 조사한다.
//!
//! ```text
//! physics_sandbox --headless --offscreen --remote 0  ◄── engine_mcp ◄── 이 테스트 (= AI 에이전트)
//!   ① 5초 진행 → physics_contacts로 10단 쌓기 맨 위(Stack9)가 무엇에 닿아 있는지, 깨어 있는 강체 수
//!   ② physics_raycast로 위에서 아래로 쏴서 맨 위 상자를 맞힘
//!   ③ physics_debug + render_screenshot → PNG에서 콜라이더 선(초록)이 상자 가장자리에 있는지
//!   ④ physics_snapshot → Space(상자 떨어뜨리기) → 1초 → physics_restore → 떨어뜨린 상자가 사라짐 (되감기)
//! ```

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::json;

use crate::m3_smoke::pixel;
use crate::mcp_smoke::{KillOnDrop, Mcp, exe, start_bridge, wait_for};
use crate::path_str;

const WIDTH: u32 = 1280;
const HEIGHT: u32 = 720;

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &[
            "build",
            "--quiet",
            "-p",
            "physics_sandbox",
            "-p",
            "engine_mcp",
        ],
    )?;
    let out = out.join("m7");
    let info = out.join("remote.json");
    let shot = out.join("colliders.png");
    let game = Command::new(exe(root, "physics_sandbox"))
        .args([
            "--headless",
            "--offscreen",
            "--size",
            &format!("{WIDTH}x{HEIGHT}"),
        ])
        .args(["--remote", "0", "--remote-info", path_str(&info)?])
        .args(["--log-dir", path_str(&out.join("logs"))?])
        .args(["--journal-dir", path_str(&out.join("journal"))?])
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("physics_sandbox 실행 실패")?;
    let mut game = KillOnDrop(game);
    wait_for(&info, Duration::from_secs(30))?;
    let mut mcp = start_bridge(root, &info)?;
    mcp.request(
        "initialize",
        &json!({ "protocolVersion": "2025-06-18", "capabilities": {},
                 "clientInfo": { "name": "xtask-m7", "version": "0" } }),
    )?;
    mcp.notify("notifications/initialized")?;
    mcp.request("tools/list", &json!({}))?;

    // ① 5초 뒤 쌓기 맨 위
    mcp.tool("time_pause", &json!({}))?;
    mcp.tool("time_step", &json!({ "frames": 300 }))?;
    let top = mcp.tool("physics_contacts", &json!({ "entity": "Stack9" }))?;
    let touching: Vec<&str> = top["contacts"]
        .as_array()
        .context("contacts")?
        .iter()
        .filter_map(|c| {
            let a = c["a_name"].as_str()?;
            let b = c["b_name"].as_str()?;
            Some(if a == "Stack9" { b } else { a })
        })
        .collect();
    if touching != ["Stack8"] {
        bail!("Stack9은 Stack8에만 닿아야 함: {top}");
    }
    let awake = top["awake_bodies"].as_u64().unwrap_or(u64::MAX);

    // ② 위에서 아래로 광선
    let ray = mcp.tool(
        "physics_raycast",
        &json!({ "x": -350.0, "y": 300.0, "dx": 0.0, "dy": -1.0 }),
    )?;
    if ray["hit"]["name"] != "Stack9" {
        bail!("광선이 맨 위 상자를 맞혀야 함: {ray}");
    }
    let distance = ray["hit"]["distance"].as_f64().unwrap_or(0.0);

    let row = check_colliders(&mut mcp, &shot, &ray)?;
    let (after_drop, after_restore) = rollback(&mut mcp)?;
    mcp.tool("engine_exit", &json!({}))?;
    let status = game.0.wait()?;
    if !status.success() {
        bail!("physics_sandbox 종료 상태 {status}");
    }
    println!(
        "    M7 물리 (AI): 5초 뒤 Stack9 ↔ [Stack8]만 접촉, 깨어 있는 강체 {awake}개 → 위에서 광선 → Stack9 (거리 {distance:.1}) → 콜라이더 표시 스크린숏 행 {row}에 초록 선 → 스냅샷·상자 투하·복원: 물체 {after_drop} → {after_restore}"
    );
    Ok(())
}

/// ③ 콜라이더 표시 + 스크린숏: Stack9의 왼쪽 가장자리(월드 x = -360, 화면 x = 280) 근처에 초록 선이 있는지. 확인한 화면 행.
fn check_colliders(mcp: &mut Mcp, shot: &Path, ray: &serde_json::Value) -> Result<u32> {
    mcp.tool("physics_debug", &json!({ "colliders": true }))?;
    mcp.tool("time_step", &json!({ "frames": 1 }))?;
    mcp.tool("render_screenshot", &json!({ "path": path_str(shot)? }))?;
    // 스크린숏은 다음 렌더에서 파일로 써진다
    mcp.tool("time_step", &json!({ "frames": 1 }))?;
    wait_for(shot, Duration::from_secs(10))?;
    // 맞은 점(윗면) 10단위 아래 = 상자 가운데 높이. 카메라 zoom 1, 원점 → 화면 y = 360 - 월드 y
    let center_y = ray["hit"]["point"][1].as_f64().unwrap_or(0.0) - 10.0;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "화면 행: 0..HEIGHT로 자른 뒤 변환"
    )]
    let row = (f64::from(HEIGHT) / 2.0 - center_y)
        .round()
        .clamp(0.0, f64::from(HEIGHT - 1)) as u32;
    let green = (276..=284).any(|x| {
        pixel(shot, x, row).is_ok_and(|[r, g, b, _]| {
            i32::from(g) > i32::from(r) + 60 && i32::from(g) > i32::from(b) + 60
        })
    });
    if !green {
        bail!("콜라이더 선이 보이지 않음: {} (행 {row})", shot.display());
    }
    Ok(row)
}

/// ④ 되감기: 저장 → Space로 상자 투하 → 1초 → 복원하면 떨어뜨린 상자만 사라진다. (투하 뒤, 복원 뒤) 물체 수.
fn rollback(mcp: &mut Mcp) -> Result<(u64, u64)> {
    mcp.tool("physics_snapshot", &json!({ "name": "before-drop" }))?;
    mcp.tool("input_key", &json!({ "key": "Space" }))?;
    mcp.tool("time_step", &json!({ "frames": 60 }))?;
    let after_drop = mcp.tool("physics_contacts", &json!({}))?["bodies"]
        .as_u64()
        .unwrap_or(0);
    let restored = mcp.tool("physics_restore", &json!({ "name": "before-drop" }))?;
    if restored["despawned"] != 1 || restored["lost"] != 0 {
        bail!("되감기: 떨어뜨린 상자 하나만 지워져야 함: {restored}");
    }
    mcp.tool("time_step", &json!({ "frames": 1 }))?;
    let after_restore = mcp.tool("physics_contacts", &json!({}))?["bodies"]
        .as_u64()
        .unwrap_or(0);
    if after_restore + 1 != after_drop {
        bail!("되감기 뒤 물체 수: {after_drop} → {after_restore}");
    }
    Ok((after_drop, after_restore))
}
