//! M57 AI 스모크: lantern에서 2D 뼈대 등불지기가 주인공이 가까우면 손을 흔들고 멀면 쉬는지(뼈 위치), 경사 칸이 삼각형 가림막이 되는지, 다각형 가림막이 그림자를 만드는지(픽셀) 확인한다.

use std::path::Path;

use anyhow::{Result, bail};
use serde_json::{Value, json};

use crate::mcp_smoke::Mcp;
use crate::smoke_util::{launch, luma, shot};

fn bone_y(mcp: &mut Mcp, bone: &str) -> Result<(f64, Value)> {
    let s = mcp.tool(
        "anim3d_status",
        &json!({ "entity": "Keeper", "bone": bone }),
    )?;
    Ok((
        s["bone"][1].as_f64().unwrap_or(f64::NAN),
        s["state"].clone(),
    ))
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "lantern", "-p", "engine_mcp"],
    )?;
    let out = out.join("m57");
    let _ = std::fs::remove_dir_all(&out);
    let (mut child, mut mcp) = launch(
        root,
        &out,
        "lantern",
        "xtask-m57",
        &["--headless", "--offscreen", "--size", "640x360"],
    )?;
    mcp.tool("time_step", &json!({ "frames": 30 }))?;

    let (hand_wave, wave) = bone_y(&mut mcp, "hand_r")?;
    let (shoulder, _) = bone_y(&mut mcp, "arm_r")?;
    let move_player = |mcp: &mut Mcp, x: f64| {
        mcp.tool(
            "component_set",
            &json!({ "entity": "Player", "component": "Transform", "path": "translation", "value": { "x": x, "y": 46.0, "z": 1.0 } }),
        )
    };
    move_player(&mut mcp, 200.0)?;
    mcp.tool("time_step", &json!({ "frames": 40 }))?;
    let (hand_idle, idle) = bone_y(&mut mcp, "hand_r")?;

    let found = mcp.tool(
        "world_query",
        &json!({ "with": ["LightOccluder2d"], "limit": 500 }),
    )?;
    let mut triangles = 0;
    for e in found["entities"].as_array().cloned().unwrap_or_default() {
        let id = e["id"].as_str().unwrap_or_default().to_owned();
        let got = mcp.tool("entity_get", &json!({ "entity": id }))?;
        if got["components"]["LightOccluder2d"]["points"]
            .as_array()
            .is_some_and(|p| p.len() == 3)
        {
            triangles += 1;
        }
    }

    move_player(&mut mcp, 56.0)?;
    mcp.tool("time_step", &json!({ "frames": 40 }))?;
    let before = shot(&mut mcp, &out.join("no_triangle.png"), 2)?.1;
    mcp.tool(
        "entity_spawn",
        &json!({ "name": "Wedge", "components": {
            "Transform": { "translation": { "x": 76.0, "y": 52.0, "z": 0.0 } },
            "LightOccluder2d": { "points": [{ "x": -4.0, "y": -6.0 }, { "x": 4.0, "y": -6.0 }, { "x": 0.0, "y": 7.0 }] }
        } }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 2 }))?;
    let after = shot(&mut mcp, &out.join("triangle.png"), 2)?.1;
    mcp.tool("engine_exit", &json!({}))?;
    let _ = child.0.wait();
    let darker = before
        .chunks(4)
        .zip(after.chunks(4))
        .filter(|(a, b)| luma(a) > luma(b) + 30)
        .count();

    if wave != json!("wave")
        || idle != json!("idle")
        || hand_wave <= shoulder
        || hand_idle >= shoulder - 1.0
        || triangles != 2
        || darker < 300
    {
        bail!(
            "M57 어긋남: 흔들기 {wave} 손 {hand_wave:.1} / 어깨 {shoulder:.1}, 쉬기 {idle} 손 {hand_idle:.1}, 경사 가림막 {triangles}, 삼각형 그림자 픽셀 {darker}"
        );
    }
    println!(
        "    M57 2D 보강 (AI, lantern): 2D 뼈대 등불지기 — 주인공 가까이 {wave} 손 y {hand_wave:.1} > 어깨 {shoulder:.1} → 멀리 {idle} 손 {hand_idle:.1} → 경사 칸 삼각형 가림막 {triangles}개 → 삼각형 가림막을 등불 옆에 두면 {darker}픽셀 어두워짐"
    );
    Ok(())
}
