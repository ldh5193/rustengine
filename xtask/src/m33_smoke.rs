//! M33 AI 스모크: 정렬 레이어·y 정렬·순서가 겹친 스프라이트의 앞뒤를 바꾸는지(스크린숏 픽셀), 픽셀 퍼펙트 배율, 렌더 보간 상태를 확인한다.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use crate::m15_smoke::connect;
use crate::mcp_smoke::{KillOnDrop, Mcp, exe, wait_for};
use crate::path_str;

/// 화면 가운데 픽셀 (카메라 원점).
fn center(mcp: &mut Mcp, path: &Path) -> Result<[u8; 3]> {
    let _ = std::fs::remove_file(path);
    mcp.tool("render_screenshot", &json!({ "path": path_str(path)? }))?;
    mcp.tool("time_step", &json!({ "frames": 1 }))?;
    wait_for(path, Duration::from_secs(10))?;
    let (width, data) = crate::m19_smoke::rgba(path)?;
    let i = (270 * width as usize + 480) * 4;
    Ok([data[i], data[i + 1], data[i + 2]])
}

fn color(c: [u8; 3]) -> &'static str {
    match c {
        [r, g, _] if r > 200 && g < 80 => "red",
        [r, g, _] if g > 200 && r < 80 => "green",
        _ => "other",
    }
}

fn square(name: &str, y: f64, z: f64, rgb: [f32; 3]) -> Value {
    json!({ "name": name, "components": {
        "Transform": { "translation": { "x": 0.0, "y": y, "z": z } },
        "Sprite": { "color": { "r": rgb[0], "g": rgb[1], "b": rgb[2], "a": 1.0 },
                    "size": { "x": 20.0, "y": 20.0 }, "layer": "actors" }
    } })
}

fn xy(v: &Value) -> Option<(f64, f64)> {
    Some((v[0].as_f64()?, v[1].as_f64()?))
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "tiles", "-p", "engine_mcp"],
    )?;
    let out = out.join("m33");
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
    let mut mcp = connect(root, &info, "xtask-m33")?;
    mcp.tool("time_pause", &json!({}))?;
    mcp.tool(
        "component_remove",
        &json!({ "entity": "Camera", "component": "CameraFollow" }),
    )?;
    mcp.tool(
        "component_set",
        &json!({ "entity": "Camera", "component": "Transform", "value": { "translation": { "x": 0.0, "y": 0.0 } } }),
    )?;
    mcp.tool("entity_spawn", &square("Upper", 5.0, 6.0, [1.0, 0.0, 0.0]))?;
    mcp.tool("entity_spawn", &square("Lower", -5.0, 5.0, [0.0, 1.0, 0.0]))?;
    mcp.tool("time_step", &json!({ "frames": 2 }))?;
    let by_z = color(center(&mut mcp, &out.join("z.png"))?);
    let layers = mcp.tool(
        "render_layers",
        &json!({ "name": "actors", "y_sort": true, "before": "foreground" }),
    )?;
    let by_y = color(center(&mut mcp, &out.join("ysort.png"))?);
    mcp.tool(
        "component_set",
        &json!({ "entity": "Upper", "component": "Sprite", "value": { "order": 1 } }),
    )?;
    let by_order = color(center(&mut mcp, &out.join("order.png"))?);
    if (by_z, by_y, by_order) != ("red", "green", "red") {
        bail!("정렬이 어긋남: z {by_z}, y 정렬 {by_y}, order {by_order}, 레이어 {layers}");
    }

    mcp.tool(
        "component_set",
        &json!({ "entity": "Camera", "component": "Camera2d", "value": { "resolution": { "x": 400.0, "y": 200.0 } } }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 1 }))?;
    let camera = mcp.tool("camera_status", &json!({}))?;
    if camera["zoom"].as_f64() != Some(2.0) || camera["pixel_perfect"] != json!(true) {
        bail!("픽셀 퍼펙트 배율이 어긋남: {camera}");
    }

    mcp.tool(
        "component_set",
        &json!({ "entity": "Roller", "component": "Interpolate", "value": {} }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 3 }))?;
    let lerp = mcp.tool("render_interpolation", &json!({ "entity": "Roller" }))?;
    mcp.tool("engine_exit", &json!({}))?;
    let _ = game.0.wait();
    let (Some(prev), Some(cur), Some(drawn)) = (
        xy(&lerp["previous"]),
        xy(&lerp["current"]),
        xy(&lerp["drawn"]),
    ) else {
        bail!("보간 상태를 읽지 못함: {lerp}");
    };
    let alpha = lerp["alpha"].as_f64().unwrap_or(-1.0);
    let expect = prev.0 + (cur.0 - prev.0) * alpha;
    if (cur.0 - prev.0).abs() < 0.1 || (drawn.0 - expect).abs() > 1e-3 {
        bail!("렌더 보간이 어긋남: {lerp}");
    }
    println!(
        "    M33 그리기 순서·보간 (AI): 겹친 두 사각형 z → {by_z}, actors y 정렬 → {by_y}, order 1 → {by_order} / 기준 400×200 → 배율 2 (정수) / Roller 지난 틱 x {:.2} → 이번 틱 {:.2}, 계수 {alpha:.3}, 그린 위치 {:.2}",
        prev.0, cur.0, drawn.0
    );
    Ok(())
}
