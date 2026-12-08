//! M48 AI 스모크: viewer3d 숲 1만 그루로 컬링·LOD·인스턴싱 통계를, 후처리(블룸·비네트·채도·노출·자동 노출)와 3D 파티클을 숫자로 확인한다.

use std::path::Path;

use anyhow::{Result, bail};
use serde_json::{Value, json};

use crate::mcp_smoke::Mcp;
use crate::smoke_util::{Shot, changed, launch, shot};

#[expect(clippy::cast_precision_loss, reason = "평균 밝기")]
fn mean(a: &Shot) -> f64 {
    let sum: u64 =
        a.1.chunks(4)
            .map(|p| u64::from(p[0]) + u64::from(p[1]) + u64::from(p[2]))
            .sum();
    sum as f64 / (a.1.len() / 4) as f64 / 3.0
}

fn post(mcp: &mut Mcp, path: &str, value: Value) -> Result<()> {
    mcp.tool(
        "component_set",
        &json!({ "entity": "Post", "component": "PostProcess3d", "path": path, "value": value }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 2 }))?;
    Ok(())
}

/// 렌더 그래프 자원 설명에서 `stats3d`의 숫자들 (물체, 컬링, LOD 바꿈, 거리로 뺌, 그리기 호출, 삼각형, 그림자 호출, 그림자 인스턴스).
fn stats3d(graph: &Value) -> Vec<u64> {
    let text = graph["resources"]
        .as_array()
        .and_then(|r| r.iter().find(|x| x["name"] == "stats3d"))
        .and_then(|x| x["desc"].as_str())
        .unwrap_or_default()
        .to_owned();
    text.split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse().ok())
        .collect()
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "viewer3d", "-p", "engine_mcp"],
    )?;
    let out = out.join("m48");
    let _ = std::fs::remove_dir_all(&out);
    let (mut game, mut mcp) = launch(
        root,
        &out,
        "viewer3d",
        "xtask-m48",
        &[
            "--headless",
            "--offscreen",
            "--size",
            "960x540",
            "--forest",
            "10000",
        ],
    )?;
    mcp.tool("time_step", &json!({ "frames": 10 }))?;
    let graph = mcp.tool("render_graph", &json!({}))?;
    let s = stats3d(&graph);
    let particles = mcp.tool("particle_stats", &json!({}))?;
    let (report, failed) = post_checks(&mut mcp, &out)?;
    mcp.tool("engine_exit", &json!({}))?;
    let _ = game.0.wait();
    let alive = particles["alive"].as_u64().unwrap_or_default();
    let stat = |i: usize| s.get(i).copied().unwrap_or_default();
    let mut problems = failed;
    if s.len() < 8 || stat(1) < 100 || stat(2) < 100 || stat(3) < 1000 || stat(4) > 60 {
        problems.push(format!("통계: {s:?}"));
    }
    if alive == 0 {
        problems.push(format!("3D 파티클 없음: {particles}"));
    }
    if !problems.is_empty() {
        bail!("3D 성능·후처리가 어긋남: {}", problems.join(", "));
    }
    println!(
        "    M48 3D 성능·후처리 (AI, viewer3d 숲 1만): 물체 {} 중 컬링 {}, LOD 바꿈 {}, 거리로 뺌 {} → 그리기 호출 {} (삼각형 {}), 그림자 호출 {} / 후처리 {} / 3D 파티클 입자 {alive}",
        stat(0),
        stat(1),
        stat(2),
        stat(3),
        stat(4),
        stat(5),
        stat(6),
        report.join(" · ")
    );
    Ok(())
}

/// 후처리 하나씩: 끄고 켠 차이, 노출·자동 노출은 평균 밝기.
fn post_checks(mcp: &mut Mcp, out: &Path) -> Result<(Vec<String>, Vec<String>)> {
    let mut report = Vec::new();
    let mut failed = Vec::new();
    let base = shot(mcp, &out.join("base.png"), 1)?;
    for (label, path, off, on, needed) in [
        ("블룸", "bloom_intensity", json!(0.0), json!(0.35), 500),
        ("비네트", "vignette", json!(0.0), json!(0.25), 5_000),
        ("채도", "saturation", json!(0.0), json!(1.05), 20_000),
    ] {
        post(mcp, path, off)?;
        let a = shot(mcp, &out.join(format!("{path}-off.png")), 1)?;
        post(mcp, path, on)?;
        let b = shot(mcp, &out.join(format!("{path}-on.png")), 1)?;
        let pixels = changed(&a, &b, 12);
        report.push(format!("{label} {pixels}"));
        if pixels < needed {
            failed.push(format!("{label} {pixels} < {needed}"));
        }
    }
    post(mcp, "exposure_compensation", json!(1.0))?;
    let bright = shot(mcp, &out.join("exposure-plus1.png"), 1)?;
    post(mcp, "exposure_compensation", json!(0.0))?;
    let camera = |mcp: &mut Mcp, ev: f64| -> Result<()> {
        mcp.tool(
            "component_set",
            &json!({ "entity": "Camera", "component": "Camera3d", "path": "exposure_ev100", "value": ev }),
        )?;
        mcp.tool("time_step", &json!({ "frames": 180 }))?;
        Ok(())
    };
    camera(mcp, 12.7)?;
    let dark = shot(mcp, &out.join("ev-plus2.png"), 1)?;
    post(mcp, "auto_exposure", json!(true))?;
    camera(mcp, 10.7)?;
    let auto_a = shot(mcp, &out.join("auto-ev10.png"), 1)?;
    camera(mcp, 12.7)?;
    let auto_b = shot(mcp, &out.join("auto-ev12.png"), 1)?;
    let (m0, m1, m2, a, b) = (
        mean(&base),
        mean(&bright),
        mean(&dark),
        mean(&auto_a),
        mean(&auto_b),
    );
    report.push(format!(
        "노출 보정 +1 평균 {m0:.0} → {m1:.0}, 카메라 2 EV 어둡게 → {m2:.0}, 자동 노출이면 {a:.0} / {b:.0}"
    ));
    if m1 <= m0 + 5.0 || m2 >= m0 * 0.7 || (a - b).abs() > a.max(1.0) * 0.15 {
        failed.push("노출·자동 노출".to_owned());
    }
    Ok((report, failed))
}
