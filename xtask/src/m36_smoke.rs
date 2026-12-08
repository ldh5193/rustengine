//! M36 AI 스모크: 스프라이트 번쩍임·디졸브·마스크를 스크린숏 픽셀로, 사용자 셰이더 오류·핫 리로드를 `render_materials`로, 발광 스프라이트가 밤 조명에도 밝은지를 확인한다.

use std::path::Path;
use std::time::Duration;

use anyhow::{Result, bail};
use serde_json::{Value, json};

use crate::mcp_smoke::Mcp;
use crate::path_str;
use crate::smoke_util::{copy_dir, edited, launch, luma, shot, world_pixel};

fn sprite(name: &str, x: f64, y: f64, size: (f64, f64), rgb: [f32; 3], extra: &Value) -> Value {
    let mut components = json!({
        "Transform": { "translation": { "x": x, "y": y, "z": 8.0 } },
        "Sprite": { "color": { "r": rgb[0], "g": rgb[1], "b": rgb[2], "a": 1.0 },
                    "size": { "x": size.0, "y": size.1 } },
    });
    if let (Some(map), Some(more)) = (components.as_object_mut(), extra.as_object()) {
        for (k, v) in more {
            map.insert(k.clone(), v.clone());
        }
    }
    json!({ "name": name, "components": components })
}

fn material_error(mcp: &mut Mcp) -> Result<Value> {
    let list = mcp.tool("render_materials", &json!({}))?;
    Ok(list["materials"]
        .as_array()
        .and_then(|m| m.iter().find(|m| m["path"] == "shaders/pulse.wgsl"))
        .map_or(Value::Null, |m| m["error"].clone()))
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "tiles", "-p", "engine_mcp"],
    )?;
    let out = out.join("m36");
    let _ = std::fs::remove_dir_all(&out);
    let assets = out.join("assets");
    copy_dir(&root.join("assets"), &assets)?;
    let (mut game, mut mcp) = launch(
        root,
        &out,
        "tiles",
        "xtask-m36",
        &[
            "--headless",
            "--offscreen",
            "--size",
            "960x540",
            "--assets",
            path_str(&assets)?,
        ],
    )?;
    mcp.tool(
        "component_remove",
        &json!({ "entity": "Camera", "component": "CameraFollow" }),
    )?;
    mcp.tool(
        "component_set",
        &json!({ "entity": "Camera", "component": "Transform", "value": { "translation": { "x": 0.0, "y": 0.0 } } }),
    )?;
    let (flash, gone, inside) = effects(&mut mcp, &out)?;
    shader_reload(&mut mcp, &assets)?;
    let (glow, ground) = emissive(&mut mcp, &out)?;
    let _ = game.0.wait();
    println!(
        "    M36 스프라이트 머티리얼 (AI, tiles): 번쩍임 {flash:?}, 디졸브 1 = 배경 {gone:?}, 마스크 안 {inside:?} / 밖 = 배경 → pulse.wgsl 정상 → 망가뜨리면 오류 보고(내장으로 그림) → 되돌리면 정상 (핫 리로드) → 밤: 발광 수정 밝기 {} → {}, 아래 땅 {} → {} (emissive2d 패스)",
        glow.0, glow.1, ground.0, ground.1
    );
    Ok(())
}

/// 번쩍임·디졸브·마스크 픽셀 (번쩍임, 디졸브, 마스크 안).
fn effects(mcp: &mut Mcp, out: &Path) -> Result<([u8; 3], [u8; 3], [u8; 3])> {
    mcp.tool("time_step", &json!({ "frames": 2 }))?;
    let before = shot(mcp, &out.join("before.png"), 1)?;
    for spawn in [
        sprite(
            "Flash",
            -40.0,
            0.0,
            (20.0, 20.0),
            [1.0, 1.0, 1.0],
            &json!({ "SpriteEffects": { "flash": 1.0, "flash_color": { "r": 1.0, "g": 0.0, "b": 0.0, "a": 1.0 } } }),
        ),
        sprite(
            "Gone",
            0.0,
            0.0,
            (20.0, 20.0),
            [1.0, 1.0, 1.0],
            &json!({ "SpriteEffects": { "dissolve": 1.0 } }),
        ),
        sprite(
            "Mask",
            40.0,
            -10.0,
            (20.0, 40.0),
            [1.0, 1.0, 1.0],
            &json!({ "SpriteMask": null }),
        ),
        sprite(
            "Inside",
            40.0,
            0.0,
            (40.0, 10.0),
            [0.0, 1.0, 0.0],
            &json!({ "SpriteEffects": { "mask": "Inside" } }),
        ),
    ] {
        mcp.tool("entity_spawn", &spawn)?;
    }
    mcp.tool("time_step", &json!({ "frames": 2 }))?;
    let after = shot(mcp, &out.join("after.png"), 1)?;
    let (flash, gone, inside, outside) = (
        world_pixel(&after, -40.0, 0.0),
        world_pixel(&after, 0.0, 0.0),
        world_pixel(&after, 35.0, 0.0),
        world_pixel(&after, 55.0, 0.0),
    );
    if flash != [255, 0, 0]
        || gone != world_pixel(&before, 0.0, 0.0)
        || inside != [0, 255, 0]
        || outside != world_pixel(&before, 55.0, 0.0)
    {
        bail!(
            "효과·마스크 픽셀이 어긋남: 번쩍임 {flash:?}, 디졸브 {gone:?}, 마스크 안 {inside:?}, 밖 {outside:?}"
        );
    }

    Ok((flash, gone, inside))
}

/// 셰이더를 망가뜨리면 오류가 보고되고 되돌리면 사라진다 (핫 리로드).
fn shader_reload(mcp: &mut Mcp, assets: &Path) -> Result<()> {
    let ok = material_error(mcp)?;
    let shader = assets.join("shaders/pulse.wgsl");
    let original = std::fs::read_to_string(&shader)?;
    std::fs::write(
        &shader,
        edited(&original, "sample(m.uv)", "sample(m.nope)")?,
    )?;
    std::thread::sleep(Duration::from_millis(1200));
    mcp.tool("time_step", &json!({ "frames": 2 }))?;
    let broken = material_error(mcp)?;
    std::fs::write(&shader, &original)?;
    std::thread::sleep(Duration::from_millis(1200));
    mcp.tool("time_step", &json!({ "frames": 2 }))?;
    let fixed = material_error(mcp)?;
    if ok != Value::Null || !broken.is_string() || fixed != Value::Null {
        bail!("셰이더 오류·리로드가 어긋남: 처음 {ok}, 망가뜨림 {broken}, 되돌림 {fixed}");
    }

    Ok(())
}

/// 밤에도 발광 수정은 밝고 아래 땅은 어둡다 ((낮, 밤) 밝기).
fn emissive(mcp: &mut Mcp, out: &Path) -> Result<((u32, u32), (u32, u32))> {
    let crystal = mcp.tool("entity_get", &json!({ "entity": "Crystal" }))?["components"]["Transform"]["translation"].clone();
    let (cx, cy) = (
        crystal["x"].as_f64().unwrap_or_default(),
        crystal["y"].as_f64().unwrap_or_default(),
    );
    mcp.tool(
        "component_set",
        &json!({ "entity": "Crystal", "component": "SpriteMaterial", "value": { "params": [0.6, 0.9, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0] } }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 1 }))?;
    let day = shot(mcp, &out.join("day.png"), 1)?;
    mcp.tool("input_key", &json!({ "key": "L" }))?;
    mcp.tool("time_step", &json!({ "frames": 2 }))?;
    let night = shot(mcp, &out.join("night.png"), 1)?;
    let graph = mcp.tool("render_graph", &json!({}))?.to_string();
    mcp.tool("engine_exit", &json!({}))?;
    let glow = (
        luma(&world_pixel(&day, cx, cy)),
        luma(&world_pixel(&night, cx, cy)),
    );
    let ground = (
        luma(&world_pixel(&day, cx, cy - 12.0)),
        luma(&world_pixel(&night, cx, cy - 12.0)),
    );
    if glow.1 * 10 < glow.0 * 8 || ground.1 * 2 > ground.0 || !graph.contains("emissive2d") {
        bail!("발광 스프라이트가 어긋남: 수정 {glow:?}, 아래 땅 {ground:?}, 그래프 {graph}");
    }
    Ok((glow, ground))
}
