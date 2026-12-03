//! M26 AI 스모크: tiles 카메라가 굴러가는 공을 맵 안에서 따라가고, 화면 좌표 변환이 실제 픽셀과 맞고, 흔들림이 사라지는지 확인한다.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value as Json, json};

use crate::m15_smoke::connect;
use crate::mcp_smoke::{KillOnDrop, Mcp, exe, wait_for};
use crate::path_str;

fn translation(mcp: &mut Mcp, name: &str) -> Result<(f64, f64)> {
    let t = mcp.tool("entity_get", &json!({ "entity": name }))?["components"]["Transform"]
        ["translation"]
        .clone();
    Ok((
        t["x"].as_f64().unwrap_or_default(),
        t["y"].as_f64().unwrap_or_default(),
    ))
}

fn pair(v: &Json) -> (f64, f64) {
    (
        v[0].as_f64().unwrap_or_default(),
        v[1].as_f64().unwrap_or_default(),
    )
}

/// 화면 (x, y) 둘레 5×5 픽셀 중 동전 노랑(빨강·초록 높고 파랑 낮음)의 수.
fn yellow_near(path: &Path, at_x: f64, at_y: f64) -> Result<usize> {
    let (width, rgba) = crate::m19_smoke::rgba(path)?;
    let width = i64::from(width);
    #[expect(clippy::cast_possible_truncation, reason = "화면 좌표")]
    let (cx, cy) = (at_x.round() as i64, at_y.round() as i64);
    let mut count = 0;
    for dy in -2..=2 {
        for dx in -2..=2 {
            let at = usize::try_from(((cy + dy) * width + cx + dx) * 4).context("화면 밖")?;
            let [r, g, b] = [rgba[at], rgba[at + 1], rgba[at + 2]];
            if r > 150 && g > 110 && b < 110 {
                count += 1;
            }
        }
    }
    Ok(count)
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "tiles", "-p", "engine_mcp"],
    )?;
    let out = out.join("m26");
    let _ = std::fs::remove_dir_all(&out);
    let info = out.join("remote.json");
    let game = Command::new(exe(root, "tiles"))
        .args(["--headless", "--offscreen", "--size", "960x540"])
        .args(["--remote", "0", "--remote-info", path_str(&info)?])
        .args(["--log-dir", path_str(&out.join("logs"))?])
        .args(["--journal-dir", path_str(&out.join("journal"))?])
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("tiles 실행 실패")?;
    let mut game = KillOnDrop(game);
    wait_for(&info, Duration::from_secs(30))?;
    let mut mcp = connect(root, &info, "xtask-m26")?;
    mcp.tool("time_pause", &json!({}))?;
    mcp.tool(
        "component_set",
        &json!({ "entity": "Camera", "component": "Camera2d", "value": { "zoom": 6.0 } }),
    )?;
    let mut start = None;
    let mut last = (0.0, 0.0);
    for _ in 0..6 {
        mcp.tool("time_step", &json!({ "frames": 20 }))?;
        let status = mcp.tool("camera_status", &json!({}))?;
        let (lo, hi) = (
            pair(&status["visible"]["min"]),
            pair(&status["visible"]["max"]),
        );
        if lo.0 < -160.01 || hi.0 > 160.01 || lo.1 < -90.01 || hi.1 > 90.01 {
            bail!("맵 밖이 보임: {status}");
        }
        last = pair(&status["position"]);
        start.get_or_insert(last);
    }
    let moved = last.0 - start.map_or(0.0, |s| s.0);

    let (rx, ry) = translation(&mut mcp, "Roller")?;
    let shot = out.join("follow.png");
    mcp.tool("render_screenshot", &json!({ "path": path_str(&shot)? }))?;
    mcp.tool("time_step", &json!({ "frames": 1 }))?;
    wait_for(&shot, Duration::from_secs(10))?;
    let status = mcp.tool("camera_status", &json!({}))?;
    let cam = pair(&status["position"]);
    // 스크린숏은 진행 전 프레임: 그때 공 위치를 화면 좌표로 (배율 6, 화면 가운데 = 카메라).
    let sx = 480.0 + (rx - cam.0) * 6.0;
    let sy = 270.0 - (ry - cam.1) * 6.0;
    let hit = yellow_near(&shot, sx, sy)?;
    let picked = mcp.tool("camera_status", &json!({ "x": 480.0, "y": 270.0 }))?["world_at"].clone();

    mcp.tool("camera_shake", &json!({ "trauma": 1.0 }))?;
    mcp.tool("time_step", &json!({ "frames": 2 }))?;
    let shaken = mcp.tool("camera_status", &json!({}))?["shake"]["offset"].clone();
    mcp.tool("time_step", &json!({ "frames": 60 }))?;
    let faded = mcp.tool("camera_status", &json!({}))?["shake"]["trauma"]
        .as_f64()
        .unwrap_or(1.0);
    let (ox, oy) = pair(&shaken);

    mcp.tool("engine_exit", &json!({}))?;
    let _ = game.0.wait();
    if moved < 20.0 || hit < 6 || ox.hypot(oy) < 1.0 || faded > 0.0 {
        bail!(
            "카메라가 어긋남: 이동 {moved:.1}, 공 자리 노랑 {hit}/25 ({sx:.0}, {sy:.0}), 흔들림 {shaken}, 1초 뒤 트라우마 {faded}, 가운데 픽셀 → {picked}"
        );
    }
    println!(
        "    M26 2D 카메라 (AI): 배율 6에서 120틱 동안 카메라 {moved:.1} 이동·맵 밖 0 → 화면의 공 자리 노랑 {hit}/25 → 흔들림 오프셋 ({ox:.1}, {oy:.1}) → 1초 뒤 트라우마 0"
    );
    Ok(())
}
