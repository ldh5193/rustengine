//! M40 AI 스모크: 블룸이 밝은 스프라이트 주변을 밝히는지, 그림자를 켠 빛이 가림막 뒤를 어둡게 하는지, 노멀맵이 빛 반대쪽 면을 어둡게 하는지 스크린숏 픽셀로 확인한다.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use crate::m15_smoke::connect;
use crate::mcp_smoke::{KillOnDrop, Mcp, exe, wait_for};
use crate::path_str;

type Shot = (u32, Vec<u8>);

fn shot(mcp: &mut Mcp, path: &Path) -> Result<Shot> {
    let _ = std::fs::remove_file(path);
    mcp.tool("render_screenshot", &json!({ "path": path_str(path)? }))?;
    mcp.tool("time_step", &json!({ "frames": 1 }))?;
    wait_for(path, Duration::from_secs(10))?;
    crate::m19_smoke::rgba(path)
}

/// 월드 (x, y)의 밝기 합 (카메라 원점, 배율 3, 960×540).
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "화면 좌표"
)]
fn luma(image: &Shot, x: f64, y: f64) -> u32 {
    let (sx, sy) = ((480.0 + x * 3.0) as usize, (270.0 - y * 3.0) as usize);
    let i = (sy * image.0 as usize + sx) * 4;
    u32::from(image.1[i]) + u32::from(image.1[i + 1]) + u32::from(image.1[i + 2])
}

fn spawn(mcp: &mut Mcp, name: &str, components: Value) -> Result<()> {
    mcp.tool(
        "entity_spawn",
        &json!({ "name": name, "components": components }),
    )?;
    Ok(())
}

fn set(mcp: &mut Mcp, entity: &str, component: &str, value: Value) -> Result<()> {
    mcp.tool(
        "component_set",
        &json!({ "entity": entity, "component": component, "value": value }),
    )?;
    Ok(())
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "tiles", "-p", "engine_mcp"],
    )?;
    let out = out.join("m40");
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
    let mut mcp = connect(root, &info, "xtask-m40")?;
    mcp.tool("time_pause", &json!({}))?;
    mcp.tool(
        "component_remove",
        &json!({ "entity": "Camera", "component": "CameraFollow" }),
    )?;
    set(
        &mut mcp,
        "Camera",
        "Transform",
        json!({ "translation": { "x": 0.0, "y": 0.0 } }),
    )?;
    spawn(
        &mut mcp,
        "Bright",
        json!({
            "Transform": { "translation": { "x": 100.0, "y": -10.0, "z": 9.0 } },
            "Sprite": { "size": { "x": 10.0, "y": 10.0 } },
        }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 2 }))?;
    let plain = shot(&mut mcp, &out.join("plain.png"))?;
    set(
        &mut mcp,
        "Camera",
        "Bloom2d",
        json!({ "intensity": 1.0, "threshold": 0.6 }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 1 }))?;
    let bloomed = shot(&mut mcp, &out.join("bloom.png"))?;
    let halo = (luma(&plain, 100.0, -1.5), luma(&bloomed, 100.0, -1.5));
    mcp.tool(
        "component_remove",
        &json!({ "entity": "Camera", "component": "Bloom2d" }),
    )?;

    night_props(&mut mcp)?;
    mcp.tool("input_key", &json!({ "key": "L" }))?;
    mcp.tool("time_step", &json!({ "frames": 3 }))?;
    let lit = shot(&mut mcp, &out.join("night.png"))?;
    let graph = mcp.tool("render_graph", &json!({}))?.to_string();
    let shadow = (luma(&lit, -60.0, 50.0), luma(&lit, -42.0, 70.0));
    mcp.tool(
        "component_remove",
        &json!({ "entity": "TestDome", "component": "SpriteNormalMap" }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 1 }))?;
    let flat = shot(&mut mcp, &out.join("flat.png"))?;
    let away = (luma(&lit, 72.0, 50.0), luma(&flat, 72.0, 50.0));
    mcp.tool("engine_exit", &json!({}))?;
    let _ = game.0.wait();
    if halo.1 <= halo.0 + 30
        || shadow.0 * 2 >= shadow.1
        || away.0 * 10 >= away.1 * 7
        || !graph.contains("normals2d")
        || !graph.contains("\"bloom\"")
    {
        bail!(
            "2D 표현이 어긋남: 블룸 가장자리 {halo:?}, 그림자 (뒤, 옆) {shadow:?}, 노멀맵 반대쪽 (노멀맵, 평면) {away:?}"
        );
    }
    println!(
        "    M40 2D 표현 (AI, tiles): 블룸 → 밝은 사각형 바로 밖 밝기 {} → {} / 그림자 켠 빛: 가림막 뒤 {} vs 옆 같은 거리 {} / 노멀맵 돔의 빛 반대쪽 {} (평면이면 {}) / 렌더 그래프 normals2d·bloom",
        halo.0, halo.1, shadow.0, shadow.1, away.0, away.1
    );
    Ok(())
}

/// 밤 장면: 그림자 켠 등불과 가림막, 낮은 빛과 노멀맵 돔.
fn night_props(mcp: &mut Mcp) -> Result<()> {
    spawn(
        mcp,
        "Lamp",
        json!({
            "Transform": { "translation": { "x": -60.0, "y": 70.0 } },
            "Light2d": { "intensity": 2.0, "radius": 60.0, "shadows": true },
        }),
    )?;
    spawn(
        mcp,
        "Bar",
        json!({
            "Transform": { "translation": { "x": -60.0, "y": 58.0 } },
            "LightOccluder2d": { "size": { "x": 30.0, "y": 3.0 } },
        }),
    )?;
    spawn(
        mcp,
        "Spot",
        json!({
            "Transform": { "translation": { "x": 30.0, "y": 50.0 } },
            "Light2d": { "intensity": 2.0, "radius": 80.0, "height": 8.0 },
        }),
    )?;
    spawn(
        mcp,
        "TestDome",
        json!({
            "Transform": { "translation": { "x": 60.0, "y": 50.0, "z": 9.0 } },
            "Sprite": { "image": { "path": "images/dome.png" }, "size": { "x": 32.0, "y": 32.0 } },
            "SpriteNormalMap": { "image": { "path": "images/dome_n.png" } },
        }),
    )?;
    Ok(())
}
