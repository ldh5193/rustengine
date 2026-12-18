//! M75 AI 스모크: viewer3d의 파란 상자에 표면 셰이더를 붙이면 줄무늬가 칠해지는지, 셰이더를 망가뜨리면 오류가 보고되고 내장 머티리얼로 그려지는지, 되돌리면 다시 칠해지는지(핫 리로드), 정점 함수가 겉모습을 바꾸는지 확인한다.

use std::path::Path;
use std::time::Duration;

use anyhow::{Result, bail};
use serde_json::{Value, json};

use crate::mcp_smoke::Mcp;
use crate::path_str;
use crate::smoke_util::{Shot, changed, copy_dir, crop, edited, launch, shot};

const SHADER: &str = "shaders/stripes.wgsl";

/// 파란 상자 둘레 (960×540 픽셀: x0, y0, x1, y1).
const CRATE: (usize, usize, usize, usize) = (510, 305, 610, 415);

/// 상자 둘레의 빨간 픽셀 수 (줄무늬 색).
fn red(image: &Shot) -> usize {
    crop(image, CRATE)
        .1
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[0] > 150 && p[1] < 90 && p[2] < 90)
        .count()
}

fn shader_error(mcp: &mut Mcp) -> Result<Value> {
    let list = mcp.tool("render_materials", &json!({}))?;
    Ok(list["materials"]
        .as_array()
        .and_then(|m| m.iter().find(|m| m["path"] == SHADER))
        .map_or(json!("없음"), |m| m["error"].clone()))
}

fn params(mcp: &mut Mcp, wave: f64) -> Result<()> {
    mcp.tool(
        "component_set",
        &json!({ "entity": "Crate", "component": "SurfaceShader3d", "value": {
            "shader": { "path": SHADER },
            "params": [1.0, 0.0, 0.0, 0.0, wave, 0.0, 0.0, 0.0]
        } }),
    )?;
    Ok(())
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "viewer3d", "-p", "engine_mcp"],
    )?;
    let out = out.join("m75");
    let _ = std::fs::remove_dir_all(&out);
    let assets = out.join("assets");
    copy_dir(&root.join("assets"), &assets)?;
    let (mut child, mut mcp) = launch(
        root,
        &out,
        "viewer3d",
        "xtask-m75",
        &[
            "--headless",
            "--offscreen",
            "--size",
            "960x540",
            "--assets",
            path_str(&assets)?,
        ],
    )?;
    mcp.tool("time_step", &json!({ "frames": 10 }))?;
    let plain = shot(&mut mcp, &out.join("plain.png"), 2)?;
    params(&mut mcp, 0.0)?;
    let striped = shot(&mut mcp, &out.join("striped.png"), 2)?;
    let ok = shader_error(&mut mcp)?;

    let file = assets.join(SHADER);
    let original = std::fs::read_to_string(&file)?;
    std::fs::write(&file, edited(&original, "in.local.y", "in.nope.y")?)?;
    std::thread::sleep(Duration::from_millis(1200));
    let broken_shot = shot(&mut mcp, &out.join("broken.png"), 2)?;
    let broken = shader_error(&mut mcp)?;
    std::fs::write(&file, &original)?;
    std::thread::sleep(Duration::from_millis(1200));
    let fixed_shot = shot(&mut mcp, &out.join("fixed.png"), 2)?;
    let fixed = shader_error(&mut mcp)?;

    params(&mut mcp, 0.12)?;
    let waved = shot(&mut mcp, &out.join("waved.png"), 2)?;
    mcp.tool("engine_exit", &json!({}))?;
    let _ = child.0.wait();

    let reds = [&plain, &striped, &broken_shot, &fixed_shot].map(red);
    let moved = changed(&crop(&fixed_shot, CRATE), &crop(&waved, CRATE), 24);
    if reds[0] > 10
        || reds[1] < 200
        || reds[2] > 10
        || reds[3] < 200
        || ok != Value::Null
        || !broken.is_string()
        || fixed != Value::Null
        || moved < 300
    {
        bail!(
            "M75 어긋남: 빨간 픽셀 처음 {} / 셰이더 {} / 망가뜨림 {} / 되돌림 {}, 오류 보고 처음 {ok} / 망가뜨림 {broken} / 되돌림 {fixed}, 정점 물결로 바뀐 픽셀 {moved}",
            reds[0],
            reds[1],
            reds[2],
            reds[3]
        );
    }
    println!(
        "    M75 3D 표면 셰이더 (AI, viewer3d): 상자에 stripes.wgsl을 붙이면 빨간 줄무늬 {} → {}픽셀, 망가뜨리면 오류 보고 + 내장으로 그림 ({}픽셀), 되돌리면 {}픽셀 (핫 리로드), 정점 물결로 {moved}픽셀이 바뀜",
        reds[0], reds[1], reds[2], reds[3]
    );
    Ok(())
}
