//! M47 AI 스모크: viewer3d에서 하늘·안개·스폿 라이트·스폿/점 그림자·노멀 맵·컷아웃·반투명·발광 텍스처를 하나씩 켜고 끄며 스크린숏 픽셀 차이를 센다.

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

fn changed(a: &Shot, b: &Shot) -> usize {
    a.1.chunks(4)
        .zip(b.1.chunks(4))
        .filter(|(p, q)| p.iter().zip(q.iter()).any(|(x, y)| x.abs_diff(*y) > 12))
        .count()
}

fn set(mcp: &mut Mcp, entity: &str, component: &str, path: &str, value: Value) -> Result<()> {
    mcp.tool(
        "component_set",
        &json!({ "entity": entity, "component": component, "path": path, "value": value }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 2 }))?;
    Ok(())
}

/// 한 값을 `off`로 바꿔 찍고 `on`으로 되돌려 찍은 두 장의 바뀐 픽셀 수.
fn toggle(
    mcp: &mut Mcp,
    out: &Path,
    (entity, component, path): (&str, &str, &str),
    (off, on): (Value, Value),
) -> Result<usize> {
    set(mcp, entity, component, path, off)?;
    let a = shot(
        mcp,
        &out.join(format!("{entity}-{path}-off.png").replace('#', "_")),
    )?;
    set(mcp, entity, component, path, on)?;
    let b = shot(
        mcp,
        &out.join(format!("{entity}-{path}-on.png").replace('#', "_")),
    )?;
    Ok(changed(&a, &b))
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "viewer3d", "-p", "engine_mcp"],
    )?;
    let out = out.join("m47");
    let _ = std::fs::remove_dir_all(&out);
    let info = out.join("remote.json");
    let game = Command::new(exe(root, "viewer3d"))
        .args(["--headless", "--offscreen", "--size", "960x540"])
        .args(["--remote", "0", "--remote-info", path_str(&info)?])
        .args(["--log-dir", path_str(&out.join("logs"))?])
        .args(["--journal-dir", path_str(&out.join("journal"))?])
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("viewer3d 실행 실패")?;
    let mut game = KillOnDrop(game);
    wait_for(&info, Duration::from_secs(30))?;
    let mut mcp = connect(root, &info, "xtask-m47")?;
    mcp.tool("time_pause", &json!({}))?;
    mcp.tool("time_step", &json!({ "frames": 5 }))?;
    let graph = mcp.tool("render_graph", &json!({}))?.to_string();
    let (report, failed) = run_checks(&mut mcp, &out)?;
    mcp.tool("engine_exit", &json!({}))?;
    let _ = game.0.wait();
    if !graph.contains("shadow_map") || !failed.is_empty() {
        bail!(
            "3D 재질·조명이 어긋남: {}\n그래프 {graph}",
            failed.join(", ")
        );
    }
    println!(
        "    M47 3D 재질·조명 (AI, viewer3d): 켜고 끈 두 장의 바뀐 픽셀 — {}",
        report.join(" / ")
    );
    Ok(())
}

/// 기능마다 켜고 끈 차이를 재서 (보고, 실패) 목록.
fn run_checks(mcp: &mut Mcp, out: &Path) -> Result<(Vec<String>, Vec<String>)> {
    let checks = [
        (
            "하늘",
            ("Sky", "Sky3d", "brightness"),
            (json!(0.0), json!(1500.0)),
            20_000,
        ),
        (
            "안개",
            ("Sky", "Fog3d", "density"),
            (json!(0.0), json!(0.012)),
            2_000,
        ),
        (
            "스폿 라이트",
            ("Spot", "SpotLight", "intensity"),
            (json!(0.0), json!(2_000_000.0)),
            2_000,
        ),
        (
            "스폿 그림자",
            ("Spot", "SpotLight", "shadows"),
            (json!(false), json!(true)),
            300,
        ),
        (
            "점광원 그림자",
            ("Lamp", "PointLight", "shadows"),
            (json!(false), json!(true)),
            300,
        ),
        (
            "노멀 맵",
            ("Bricks#0", "Material3d", "normal_scale"),
            (json!(0.0), json!(1.0)),
            100,
        ),
        (
            "컷아웃",
            ("Leaf#0", "Material3d", "alpha_mode"),
            (json!("Opaque"), json!("Mask")),
            100,
        ),
        (
            "반투명",
            ("Glass#0", "Material3d", "alpha_mode"),
            (json!("Opaque"), json!("Blend")),
            300,
        ),
        (
            "발광 텍스처",
            ("Screen#0", "Material3d", "emissive_strength"),
            (json!(0.0), json!(3000.0)),
            300,
        ),
    ];
    let mut report = Vec::new();
    let mut failed = Vec::new();
    for (label, target, values, needed) in checks {
        let pixels = toggle(mcp, out, target, values)?;
        report.push(format!("{label} {pixels}"));
        if pixels < needed {
            failed.push(format!("{label}: 바뀐 픽셀 {pixels} < {needed}"));
        }
    }
    Ok((report, failed))
}
