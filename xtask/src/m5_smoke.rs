//! M5 완료 기준 자동화: "실행 중 코드 수정이 즉시 반영, 월드 유지한 채 재시작".
//!
//! ```text
//! ① Luau 리로드: dodge 실행 중 scripts/coin.luau를 "동전을 빨갛게"로 바꿔 저장 → 스크린숏의 동전 자리가 빨강
//! ② 2단 재시작: rengine live dodge 실행 → 플레이어를 오른쪽으로 옮김 → 게임 소스 저장(수정 시각 갱신)
//!    → 감독자가 빌드·스냅샷·재시작 → 새 프로세스에서 플레이어 위치가 그대로, MCP 브리지도 다시 붙음
//! ```
//! 1단(subsecond 핫패치)은 dx와 fat 빌드(첫 빌드 약 3분)가 필요해 수동 확인 (docs/spikes/subsecond.md).

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde_json::{Value as Json, json};

use crate::m3_smoke::pixel;
use crate::mcp_smoke::{KillOnDrop, Mcp, exe, start_bridge, wait_for};
use crate::path_str;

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

fn init(mcp: &mut Mcp) -> Result<()> {
    mcp.request(
        "initialize",
        &json!({ "protocolVersion": "2025-06-18", "capabilities": {},
                 "clientInfo": { "name": "xtask-m5", "version": "0" } }),
    )?;
    mcp.notify("notifications/initialized")?;
    mcp.request("tools/list", &json!({}))?;
    Ok(())
}

fn eval(mcp: &mut Mcp, code: &str) -> Result<Json> {
    Ok(mcp.tool("script_eval", &json!({ "code": code }))?["result"].clone())
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    let out = out.join("m5");
    let assets = out.join("assets");
    copy_dir(&root.join("assets"), &assets)?;
    script_reload(root, &out, &assets)?;
    live_restart(root, &out, &assets)
}

/// ① 실행 중 Luau 스크립트 수정 → 다음 프레임부터 새 코드.
fn script_reload(root: &Path, out: &Path, assets: &Path) -> Result<()> {
    let info = out.join("remote-a.json");
    let game = Command::new(exe(root, "dodge"))
        .args(["--headless", "--offscreen", "--remote", "0"])
        .args(["--assets", path_str(assets)?])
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
    init(&mut mcp)?;
    mcp.tool("time_pause", &json!({}))?;
    // 동전 3은 (0, 40) → 화면 (640, 240)
    let (x, y) = (640, 360 - 40 * 3);
    let before_shot = out.join("script-before.png");
    mcp.tool(
        "render_screenshot",
        &json!({ "path": path_str(&before_shot)? }),
    )?;
    let script = assets.join("scripts/coin.luau");
    let original = std::fs::read_to_string(&script)?;
    let red = original.replace(
        "function Coin.on_update(self: Entity, dt: number)\n",
        "function Coin.on_update(self: Entity, dt: number)\n\tself.Sprite.color = { r = 1, g = 0, b = 0, a = 1 }\n",
    );
    if red == original {
        bail!("coin.luau의 on_update를 찾지 못함");
    }
    std::fs::write(&script, red)?;
    std::thread::sleep(Duration::from_millis(1200)); // 감시 주기 0.3초 + 여유
    mcp.tool("time_step", &json!({ "frames": 1 }))?;
    let after_shot = out.join("script-after.png");
    mcp.tool(
        "render_screenshot",
        &json!({ "path": path_str(&after_shot)? }),
    )?;
    let list = mcp.tool("script_list", &json!({}))?;
    mcp.tool("engine_exit", &json!({}))?;
    let _ = game.0.wait()?;
    let before = pixel(&before_shot, x, y)?;
    let after = pixel(&after_shot, x, y)?;
    if before != [255, 210, 80, 255] || after[1] != 0 || after[2] != 0 || after[0] < 200 {
        bail!("스크립트 리로드 전후 동전 픽셀이 예상과 다름: {before:?} → {after:?} ({list})");
    }
    println!(
        "    M5 Luau 리로드: 실행 중 coin.luau 수정 → 동전 픽셀 {before:?} → {after:?} (버전 {})",
        list["scripts"][0]["version"]
    );
    Ok(())
}

/// MCP 브리지는 끊긴 뒤 다음 호출에서 다시 붙는다 — 재시작 직후 한두 번은 실패할 수 있다.
fn retry(mcp: &mut Mcp, name: &str, args: &Json) -> Result<Json> {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        match mcp.tool(name, args) {
            Ok(value) => return Ok(value),
            Err(error) if Instant::now() < deadline => {
                let _ = error;
                std::thread::sleep(Duration::from_millis(200));
            }
            Err(error) => return Err(error),
        }
    }
}

fn pid(info: &Path) -> Option<u64> {
    let text = std::fs::read_to_string(info).ok()?;
    serde_json::from_str::<Json>(&text).ok()?["pid"].as_u64()
}

/// ② `rengine live`: 소스 저장 → 빌드 → 스냅샷 → 재시작 → 복원.
fn live_restart(root: &Path, out: &Path, assets: &Path) -> Result<()> {
    let info = out.join("remote-b.json");
    let log = std::fs::File::create(out.join("live.log"))?;
    let supervisor = Command::new(exe(root, "rengine"))
        .args(["live", "dodge", "--", "--headless"])
        .args(["--assets", path_str(assets)?])
        .args(["--remote-info", path_str(&info)?])
        .args(["--log-dir", path_str(&out.join("logs"))?])
        .args(["--journal-dir", path_str(&out.join("journal"))?])
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log)
        .spawn()
        .context("rengine live 실행 실패")?;
    let mut supervisor = KillOnDrop(supervisor);
    wait_for(&info, Duration::from_secs(120))?;
    let first = pid(&info).context("pid")?;
    let mut mcp = start_bridge(root, &info)?;
    init(&mut mcp)?;
    retry(&mut mcp, "time_pause", &json!({}))?;
    mcp.tool("input_key", &json!({ "key": "D", "mode": "Press" }))?;
    mcp.tool("time_step", &json!({ "frames": 30 }))?;
    mcp.tool("input_key", &json!({ "key": "D", "mode": "Release" }))?;
    let x = "return world.find('Player').Transform.translation.x";
    let before = eval(&mut mcp, x)?;

    // 게임 소스를 "저장" (내용은 그대로, 수정 시각만) → cargo가 다시 빌드한다
    let source = std::fs::File::options()
        .write(true)
        .open(root.join("examples/dodge/src/lib.rs"))?;
    source.set_modified(std::time::SystemTime::now())?;
    drop(source);
    let started = Instant::now();
    while pid(&info).is_none_or(|p| p == first) {
        if started.elapsed() > Duration::from_secs(180) {
            bail!(
                "재시작되지 않음: {}",
                std::fs::read_to_string(out.join("live.log")).unwrap_or_default()
            );
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let status = retry(&mut mcp, "live_status", &json!({}))?;
    let after = eval(&mut mcp, x)?;
    mcp.tool("engine_exit", &json!({}))?;
    let code = supervisor.0.wait()?;
    let moved = before.as_f64().unwrap_or(0.0);
    if status["restored"].is_null()
        || (moved - after.as_f64().unwrap_or(f64::NAN)).abs() > 1e-6
        || moved < 10.0
        || !code.success()
    {
        bail!(
            "2단 재시작 결과가 예상과 다름: x {before} → {after}, status {status}, 감독자 {code}"
        );
    }
    println!(
        "    M5 2단 재시작: 플레이어 x={moved:.1} → 소스 저장 → 빌드·스냅샷·재시작({:.1}초) → 새 프로세스에서 x={moved:.1}, 엔티티 {}개 복원, MCP 재연결",
        started.elapsed().as_secs_f32(),
        status["restored"]["entities"]
    );
    Ok(())
}
