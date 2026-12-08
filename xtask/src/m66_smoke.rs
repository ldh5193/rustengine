//! M66 AI 스모크: viewer3d에서 반사 프로브의 확산 간접광(`diffuse`)을 켜면 흰 공의 그늘진 쪽이 주변(햇빛 받은 바닥)에서 튄 빛으로 밝아지고, 옆의 빛나는 벽 색(빨강·초록)이 공에 번지는지 확인한다.

use std::path::Path;

use anyhow::{Result, bail};
use serde_json::{Value, json};

use crate::mcp_smoke::Mcp;
use crate::smoke_util::{Shot, launch, set_component, shot};

/// 공에서 벽을 보는 쪽 (960×540 화면 픽셀: x0, y0, x1, y1).
const WALL_SIDE: (usize, usize, usize, usize) = (328, 235, 350, 262);
/// 공의 그늘진 쪽.
const SHADE_SIDE: (usize, usize, usize, usize) = (410, 215, 435, 285);
/// 벽 발광 밝기 (cd/m², 햇빛 받은 바닥보다 밝게).
const WALL_GLOW: f64 = 6000.0;

/// 영역의 평균 (빨강, 초록).
fn mean(image: &Shot, (x0, y0, x1, y1): (usize, usize, usize, usize)) -> (f64, f64) {
    let width = image.0 as usize;
    let (mut r, mut g, mut n) = (0.0, 0.0, 0.0);
    for y in y0..y1 {
        for x in x0..x1 {
            let i = (y * width + x) * 4;
            r += f64::from(image.1[i]);
            g += f64::from(image.1[i + 1]);
            n += 1.0;
        }
    }
    (r / n, g / n)
}

fn wall_material(red: bool) -> Value {
    let (r, g) = if red { (1.0, 0.0) } else { (0.0, 1.0) };
    let color = json!({ "r": r, "g": g, "b": 0.0, "a": 1.0 });
    json!({ "base_color": color, "emissive": color, "emissive_strength": WALL_GLOW })
}

/// 벽 색·확산 세기를 정하고 다시 구운 뒤 찍는다.
fn capture(mcp: &mut Mcp, path: &Path, red: bool, diffuse: f64) -> Result<Shot> {
    set_component(mcp, "Wall", "Material3d", None, wall_material(red))?;
    set_component(
        mcp,
        "Probe",
        "ReflectionProbe3d",
        Some("diffuse"),
        json!(diffuse),
    )?;
    mcp.tool("render_probe_bake", &json!({}))?;
    mcp.tool("time_step", &json!({ "frames": 3 }))?;
    shot(mcp, path, 2)
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "viewer3d", "-p", "engine_mcp"],
    )?;
    let out = out.join("m66");
    let _ = std::fs::remove_dir_all(&out);
    let (mut child, mut mcp) = launch(
        root,
        &out,
        "viewer3d",
        "xtask-m66",
        &["--headless", "--offscreen", "--size", "960x540"],
    )?;
    mcp.tool("time_step", &json!({ "frames": 10 }))?;
    set_component(
        &mut mcp,
        "Post",
        "PostProcess3d",
        Some("bloom_intensity"),
        json!(0.0),
    )?;
    for (name, components) in [
        (
            "Ball",
            json!({
                "Transform": { "translation": { "x": 0.0, "y": 2.5, "z": 3.0 } },
                "Mesh3d": { "source": { "Sphere": { "radius": 1.0, "segments": 64 } } },
                "Material3d": { "roughness": 1.0, "base_color": { "r": 0.9, "g": 0.9, "b": 0.9, "a": 1.0 } }
            }),
        ),
        (
            "Wall",
            json!({
                "Transform": { "translation": { "x": -4.0, "y": 2.5, "z": 3.0 } },
                "Mesh3d": { "source": { "Cube": { "size": 2.5 } } },
                "Material3d": wall_material(true)
            }),
        ),
        (
            "Probe",
            json!({
                "Transform": { "translation": { "x": -1.9, "y": 2.5, "z": 3.0 } },
                "ReflectionProbe3d": { "extent": { "x": 6.0, "y": 4.0, "z": 6.0 } }
            }),
        ),
    ] {
        mcp.tool(
            "entity_spawn",
            &json!({ "name": name, "components": components }),
        )?;
    }
    let red_off = capture(&mut mcp, &out.join("red_off.png"), true, 0.0)?;
    let green_off = capture(&mut mcp, &out.join("green_off.png"), false, 0.0)?;
    let green_on = capture(&mut mcp, &out.join("green_on.png"), false, 1.0)?;
    let red_on = capture(&mut mcp, &out.join("red_on.png"), true, 1.0)?;
    mcp.tool("engine_exit", &json!({}))?;
    let _ = child.0.wait();

    // 빨간 벽일 때와 초록 벽일 때의 (빨강 − 초록) 차이 = 벽 색이 번진 정도
    let bleed = |red: &Shot, green: &Shot| {
        let (a, b) = (mean(red, WALL_SIDE), mean(green, WALL_SIDE));
        (a.0 - a.1) - (b.0 - b.1)
    };
    let (bleed_off, bleed_on) = (bleed(&red_off, &green_off), bleed(&red_on, &green_on));
    let (shade_off, shade_on) = (mean(&red_off, SHADE_SIDE).0, mean(&red_on, SHADE_SIDE).0);
    if bleed_on < bleed_off + 20.0 || shade_on < shade_off + 15.0 {
        bail!(
            "M66 어긋남: 벽 색 번짐 끔 {bleed_off:.1} / 켬 {bleed_on:.1}, 그늘 쪽 밝기 끔 {shade_off:.1} / 켬 {shade_on:.1}"
        );
    }
    println!(
        "    M66 라이트 프로브 (AI, viewer3d): 확산 간접광 켬 → 흰 공의 그늘 쪽 밝기 {shade_off:.0} → {shade_on:.0} (바닥에서 튄 빛), 벽 쪽 색 번짐(빨강 벽 − 초록 벽) {bleed_off:.0} → {bleed_on:.0}"
    );
    Ok(())
}
