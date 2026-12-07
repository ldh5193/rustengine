//! M49 AI 스모크: 지형 위 캐릭터, `terrain.raise`로 언덕을 만들어 높이·광선·걸어 오르기, `terrain.paint`로 화면 변화, `terrain.flatten`·`terrain.save`를 확인한다.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use crate::m15_smoke::{connect, copy_dir};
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

fn changed(a: &Shot, b: &Shot) -> usize {
    a.1.chunks(4)
        .zip(b.1.chunks(4))
        .filter(|(p, q)| p.iter().zip(q.iter()).any(|(x, y)| x.abs_diff(*y) > 12))
        .count()
}

fn height(mcp: &mut Mcp, x: f64, z: f64) -> Result<f64> {
    let h = mcp.tool(
        "terrain_height",
        &json!({ "entity": "Valley", "x": x, "z": z }),
    )?;
    Ok(h["height"].as_f64().unwrap_or(f64::NAN))
}

fn brush(mcp: &mut Mcp, tool: &str, args: Value) -> Result<Value> {
    let mut args = args;
    args["entity"] = json!("Valley");
    let out = mcp.tool(tool, &args)?;
    mcp.tool("time_step", &json!({ "frames": 2 }))?;
    Ok(out)
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "third_person", "-p", "engine_mcp"],
    )?;
    let out = out.join("m49");
    let _ = std::fs::remove_dir_all(&out);
    let assets = out.join("assets");
    copy_dir(&root.join("assets"), &assets)?;
    let before = std::fs::read(assets.join("terrain/valley_height.png")).unwrap_or_default();
    let info = out.join("remote.json");
    let game = Command::new(exe(root, "third_person"))
        .args([
            "--headless",
            "--offscreen",
            "--size",
            "960x540",
            "--scene",
            "scenes/terrain.scene.ron",
        ])
        .args(["--assets", path_str(&assets)?])
        .args(["--remote", "0", "--remote-info", path_str(&info)?])
        .args(["--log-dir", path_str(&out.join("logs"))?])
        .args(["--journal-dir", path_str(&out.join("journal"))?])
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("third_person 실행 실패")?;
    let mut game = KillOnDrop(game);
    wait_for(&info, Duration::from_secs(60))?;
    let mut mcp = connect(root, &info, "xtask-m49")?;
    mcp.tool("time_pause", &json!({}))?;
    mcp.tool("time_step", &json!({ "frames": 10 }))?;
    let standing = mcp.tool("physics3d_character", &json!({ "entity": "Player" }))?;
    let ground = height(&mut mcp, 0.0, 10.0)?;
    let flat = height(&mut mcp, 0.0, 0.0)?;
    brush(
        &mut mcp,
        "terrain_raise",
        json!({ "x": 0.0, "z": 0.0, "radius": 8.0, "amount": 3.0 }),
    )?;
    let raised = height(&mut mcp, 0.0, 0.0)?;
    let ray = mcp.tool(
        "physics3d_raycast",
        &json!({ "x": 0.0, "y": 60.0, "z": 0.0, "dx": 0.0, "dy": -1.0, "dz": 0.0 }),
    )?;
    let ray_y = 60.0 - ray["hit"]["distance"].as_f64().unwrap_or(99.0);
    mcp.tool("input_key", &json!({ "key": "W", "mode": "Press" }))?;
    mcp.tool("time_step", &json!({ "frames": 200 }))?;
    mcp.tool("input_key", &json!({ "key": "W", "mode": "Release" }))?;
    mcp.tool("time_step", &json!({ "frames": 5 }))?;
    let climbed = mcp.tool("physics3d_character", &json!({ "entity": "Player" }))?;
    let plain = shot(&mut mcp, &out.join("plain.png"))?;
    brush(
        &mut mcp,
        "terrain_paint",
        json!({ "x": 0.0, "z": 0.0, "radius": 10.0, "layer": 2 }),
    )?;
    let painted = shot(&mut mcp, &out.join("painted.png"))?;
    brush(
        &mut mcp,
        "terrain_flatten",
        json!({ "x": 0.0, "z": 0.0, "radius": 10.0, "height": flat }),
    )?;
    let flattened = height(&mut mcp, 0.0, 0.0)?;
    let saved = mcp.tool("terrain_save", &json!({ "entity": "Valley" }))?;
    mcp.tool("engine_exit", &json!({}))?;
    let _ = game.0.wait();
    let after = std::fs::read(assets.join("terrain/valley_height.png")).unwrap_or_default();
    let pos_y = |v: &Value| v["position"][1].as_f64().unwrap_or_default();
    let pixels = changed(&plain, &painted);
    if standing["ground_name"] != json!("Valley")
        || (pos_y(&standing) - ground).abs() > 0.05
        || (raised - flat - 3.0).abs() > 0.05
        || (ray_y - raised).abs() > 0.1
        || pos_y(&climbed) < flat + 1.0
        || pixels < 2_000
        || (flattened - flat).abs() > 0.05
        || saved["written"].as_array().map_or(0, Vec::len) != 2
        || after == before
    {
        bail!(
            "지형이 어긋남: 서 있음 {standing} (땅 {ground:.3}), 높이 {flat:.2} → {raised:.2} (광선 {ray_y:.2}), 오른 뒤 {climbed}, 칠한 픽셀 {pixels}, 평평하게 {flattened:.2}, 저장 {saved}"
        );
    }
    println!(
        "    M49 지형 (AI, third_person 골짜기 128 m): 캐릭터가 지형 위 {:.2} m (지형 높이 {ground:.2}) → terrain_raise 반지름 8 +3 m: 가운데 {flat:.2} → {raised:.2} (광선 {ray_y:.2}) → W 3초: 언덕 위 {:.2} m → terrain_paint 바위: 바뀐 픽셀 {pixels} → terrain_flatten {flattened:.2} → terrain_save 2파일",
        pos_y(&standing),
        pos_y(&climbed)
    );
    Ok(())
}
