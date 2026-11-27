//! M11 AI 쪽 확인: AI가 MCP로 3D 물리와 소리를 조사한다.
//!
//! ```text
//! sandbox3d --headless --offscreen --remote 0  ◄── engine_mcp ◄── 이 테스트 (= AI 에이전트)
//!   ① 탑: 10단 상자 탑이 2초 동안 서 있다 (entity_get), physics3d_raycast가 위에서 맨 위 상자를 맞힌다
//!   ② 소리 방향: 카메라 왼쪽의 발전기 반복음 → audio_capture의 왼쪽 RMS가 크다
//!   ③ 되감기 준비: physics3d_snapshot
//!   ④ 던지기: 공을 탑 위로 옮기고 속도를 준다 (component_set) → 탑이 무너지고 충돌음이 난다
//!   ⑤ 콜라이더 표시: physics3d_debug 켠 화면과 끈 화면이 다르다 (3D 선)
//!   ⑥ 되감기: physics3d_restore → 같은 입력 → 맨 위 상자 위치가 비트 단위로 같다
//! ```

use std::io::BufReader;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value as Json, json};

use crate::mcp_smoke::{KillOnDrop, Mcp, exe, start_bridge, wait_for};
use crate::path_str;

fn rgba(path: &Path) -> Result<Vec<u8>> {
    let file = std::fs::File::open(path).with_context(|| format!("{} 열기", path.display()))?;
    let mut reader = png::Decoder::new(BufReader::new(file)).read_info()?;
    let mut buffer = vec![0; reader.output_buffer_size().context("크기")?];
    reader.next_frame(&mut buffer)?;
    Ok(buffer)
}

fn shot(mcp: &mut Mcp, path: &Path) -> Result<Vec<u8>> {
    mcp.tool("render_screenshot", &json!({ "path": path_str(path)? }))?;
    mcp.tool("time_step", &json!({ "frames": 1 }))?;
    wait_for(path, Duration::from_secs(10))?;
    rgba(path)
}

fn top(mcp: &mut Mcp) -> Result<[f64; 3]> {
    let e = mcp.tool("entity_get", &json!({ "entity": "Box9" }))?;
    let t = &e["components"]["Transform"]["translation"];
    Ok([
        t["x"].as_f64().context("x")?,
        t["y"].as_f64().context("y")?,
        t["z"].as_f64().context("z")?,
    ])
}

fn rms(capture: &Json, channel: usize) -> f64 {
    capture["rms"][channel].as_f64().unwrap_or(0.0)
}

/// 공을 탑 위쪽으로 옮겨 탑 쪽으로 던진다 (같은 입력 = 같은 명령).
fn throw(mcp: &mut Mcp) -> Result<()> {
    mcp.tool(
        "component_set",
        &json!({ "entity": "Roller", "component": "Transform",
                 "value": { "translation": { "x": 0.0, "y": 8.0, "z": 5.0 } } }),
    )?;
    mcp.tool(
        "component_set",
        &json!({ "entity": "Roller", "component": "Velocity3d",
                 "value": { "linear": { "x": 0.0, "y": 0.0, "z": -18.0 } } }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 120 }))?;
    Ok(())
}

/// ① 탑이 서 있고 광선이 맨 위 상자를 맞힌다, ② 발전기 소리는 왼쪽이 크다. (이동 거리, 맨 위 위치, 캡처)
fn tower_and_hum(mcp: &mut Mcp) -> Result<(f64, [f64; 3], Json)> {
    // ① 탑
    let before = top(mcp)?;
    mcp.tool("time_step", &json!({ "frames": 120 }))?;
    let after = top(mcp)?;
    let drift = (0..3)
        .map(|i| (after[i] - before[i]).powi(2))
        .sum::<f64>()
        .sqrt();
    if drift > 0.02 || after[1] < 9.4 {
        bail!("탑이 서 있지 않음: {before:?} → {after:?}");
    }
    let ray = mcp.tool(
        "physics3d_raycast",
        &json!({ "x": after[0], "y": 30.0, "z": after[2], "dx": 0.0, "dy": -1.0, "dz": 0.0 }),
    )?;
    if ray["hit"]["name"] != "Box9" {
        bail!("위에서 쏜 광선이 맨 위 상자에 맞아야 함: {ray}");
    }

    // ② 소리 방향 (발전기는 카메라 왼쪽)
    let hum = mcp.tool("audio_capture", &json!({ "seconds": 1.0 }))?;
    if rms(&hum, 0) < rms(&hum, 1) * 1.3 || rms(&hum, 0) < 0.005 {
        bail!("발전기 소리는 왼쪽이 커야 함: {hum}");
    }

    Ok((drift, after, hum))
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "sandbox3d", "-p", "engine_mcp"],
    )?;
    let out = out.join("m11");
    let info = out.join("remote.json");
    let game = Command::new(exe(root, "sandbox3d"))
        .args(["--headless", "--offscreen", "--size", "1280x720"])
        .args(["--remote", "0", "--remote-info", path_str(&info)?])
        .args(["--log-dir", path_str(&out.join("logs"))?])
        .args(["--journal-dir", path_str(&out.join("journal"))?])
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("sandbox3d 실행 실패")?;
    let mut game = KillOnDrop(game);
    wait_for(&info, Duration::from_secs(30))?;
    let mut mcp = start_bridge(root, &info)?;
    mcp.request(
        "initialize",
        &json!({ "protocolVersion": "2025-06-18", "capabilities": {},
                 "clientInfo": { "name": "xtask-m11", "version": "0" } }),
    )?;
    mcp.notify("notifications/initialized")?;
    mcp.tool("time_pause", &json!({}))?;
    mcp.tool("time_step", &json!({ "frames": 30 }))?;

    let (drift, after, hum) = tower_and_hum(&mut mcp)?;

    // ③ 저장 → ④ 던지기
    mcp.tool("physics3d_snapshot", &json!({ "name": "before" }))?;
    throw(&mut mcp)?;
    let fallen = top(&mut mcp)?;
    if fallen[1] > 6.0 {
        bail!("탑이 무너져야 함: 맨 위 상자 {fallen:?}");
    }
    let crash = mcp.tool(
        "audio_capture",
        &json!({ "seconds": 2.0, "path": path_str(&out.join("impacts.wav"))? }),
    )?;
    let loud = crash["envelope"].as_array().map_or(0, |e| {
        e.iter()
            .filter(|v| v.as_f64().unwrap_or(0.0) > 0.03)
            .count()
    });
    if loud < 2 {
        bail!("충돌음이 들려야 함: {crash}");
    }

    // ⑤ 콜라이더 표시
    let plain = shot(&mut mcp, &out.join("plain.png"))?;
    mcp.tool("physics3d_debug", &json!({ "colliders": true }))?;
    let debug = shot(&mut mcp, &out.join("colliders.png"))?;
    mcp.tool("physics3d_debug", &json!({ "colliders": false }))?;
    let changed = plain
        .chunks(4)
        .zip(debug.chunks(4))
        .filter(|(a, b)| a.iter().zip(b.iter()).any(|(x, y)| x.abs_diff(*y) > 40))
        .count();
    if changed < 500 {
        bail!("콜라이더 선이 보여야 함: 바뀐 픽셀 {changed}");
    }

    // ⑥ 되감기: 같은 입력이면 같은 결과
    let restored = mcp.tool("physics3d_restore", &json!({ "name": "before" }))?;
    if restored["lost"] != 0 {
        bail!("되감기 실패: {restored}");
    }
    throw(&mut mcp)?;
    let again = top(&mut mcp)?;
    // 첫 던지기 뒤에는 스크린숏용으로 2프레임 더 돌았으므로, 같은 시점(던지고 120프레임)인 fallen과 비교한다
    if again
        .iter()
        .zip(fallen.iter())
        .any(|(a, b)| a.to_bits() != b.to_bits())
    {
        bail!("되감기 후 재진행이 달라짐: {fallen:?} / {again:?}");
    }

    mcp.tool("engine_exit", &json!({}))?;
    let status = game.0.wait()?;
    if !status.success() {
        bail!("sandbox3d 종료 상태 {status}");
    }
    println!(
        "    M11 3D 물리·소리 (AI): 탑 2초 이동 {drift:.4} m → 광선이 Box9 → 발전기 RMS 왼쪽 {:.3} / 오른쪽 {:.3} → 던지기: 맨 위 y {:.2} → {:.2}, 충돌음 큰 구간 {loud}개 → 콜라이더 선 픽셀 {changed}개 → 되감기 후 같은 입력: 맨 위 상자 비트 동일",
        rms(&hum, 0),
        rms(&hum, 1),
        after[1],
        fallen[1]
    );
    Ok(())
}
