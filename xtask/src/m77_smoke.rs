//! M77 AI 스모크: viewer3d를 절반 배율로 그리면서 카메라를 조금씩 돌려도 매끈한 구슬의 정반사가 블룸으로 번쩍이지 않는지(구슬 둘레 밝기가 고른지), 화면 배율 그대로일 때와 밝기가 비슷한지 확인한다.

use std::path::Path;

use anyhow::{Result, bail};
use serde_json::json;

use crate::mcp_smoke::Mcp;
use crate::smoke_util::{launch, region_mean, set_component, shot};

/// 구슬 무더기 둘레 (960×540 픽셀: x0, y0, x1, y1).
const BALLS: (usize, usize, usize, usize) = (380, 190, 600, 320);
/// 카메라를 돌리는 횟수와 한 번에 도는 각 (라디안).
/// 처음 좌우 각 (viewer3d 기본값).
const YAW: f64 = 0.6;
const TURNS: usize = 8;
const TURN: f64 = 0.004;
/// 구슬 둘레 평균 밝기가 흔들려도 되는 폭 (0..255).
const STEADY: f64 = 3.0;

/// 카메라를 조금씩 돌리며 찍은 구슬 둘레 평균 밝기들.
fn sweep(mcp: &mut Mcp, out: &Path, name: &str) -> Result<Vec<f64>> {
    (0..TURNS)
        .map(|i| {
            #[expect(clippy::cast_precision_loss, reason = "몇 번째인지 (작은 수)")]
            let yaw = YAW + TURN * i as f64;
            set_component(mcp, "Camera", "Orbit", Some("yaw"), json!(yaw))?;
            let image = shot(mcp, &out.join(format!("{name}{i}.png")), 2)?;
            Ok(region_mean(&image, BALLS).iter().sum::<f64>() / 3.0)
        })
        .collect()
}

fn spread(values: &[f64]) -> f64 {
    let high = values.iter().copied().fold(f64::MIN, f64::max);
    let low = values.iter().copied().fold(f64::MAX, f64::min);
    high - low
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "viewer3d", "-p", "engine_mcp"],
    )?;
    let out = out.join("m77");
    let _ = std::fs::remove_dir_all(&out);
    let (mut child, mut mcp) = launch(
        root,
        &out,
        "viewer3d",
        "xtask-m77",
        &["--headless", "--offscreen", "--size", "960x540"],
    )?;
    mcp.tool("time_step", &json!({ "frames": 10 }))?;
    let full = sweep(&mut mcp, &out, "full")?;
    set_component(&mut mcp, "Camera", "Camera3d", Some("sharpen"), json!(0.0))?;
    set_component(
        &mut mcp,
        "Camera",
        "Camera3d",
        Some("render_scale"),
        json!(0.5),
    )?;
    let half = sweep(&mut mcp, &out, "half")?;
    mcp.tool("engine_exit", &json!({}))?;
    let _ = child.0.wait();

    let (full_spread, half_spread) = (spread(&full), spread(&half));
    let apart = full
        .iter()
        .zip(&half)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f64::max);
    if half_spread > STEADY || full_spread > STEADY || apart > STEADY {
        bail!(
            "M77 어긋남: 구슬 둘레 밝기 — 화면 배율 {full:.1?} (폭 {full_spread:.2}), 절반 배율 {half:.1?} (폭 {half_spread:.2}), 두 배율의 가장 큰 차 {apart:.2}"
        );
    }
    println!(
        "    M77 정반사 안정화 (AI, viewer3d 960×540): 카메라를 {TURNS}번 조금씩 돌릴 때 구슬 둘레 평균 밝기의 폭 — 화면 배율 {full_spread:.2}, 절반 배율 {half_spread:.2}, 같은 자세에서 두 배율의 가장 큰 차 {apart:.2}"
    );
    Ok(())
}
