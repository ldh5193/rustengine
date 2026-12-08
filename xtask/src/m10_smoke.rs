//! M10 AI 스모크: MCP로 비헤이비어 트리를 검사·비교·핫 리로드하고 전이와 그래프 뷰를 확인한다.

use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value as Json, json};

use crate::mcp_smoke::Mcp;
use crate::path_str;
use crate::smoke_util::{copy_dir, edited, launch, rgba, shot_after};

fn guard_pos(mcp: &mut Mcp) -> Result<(f64, f64)> {
    let guard = mcp.tool("entity_get", &json!({ "entity": "Guard" }))?;
    let at = &guard["components"]["Transform"]["translation"];
    Ok((
        at["x"].as_f64().context("Guard 위치 없음")?,
        at["y"].as_f64().context("Guard 위치 없음")?,
    ))
}

fn walked(mcp: &mut Mcp) -> Result<f64> {
    let (x0, y0) = guard_pos(mcp)?;
    mcp.tool("time_step", &json!({ "frames": 30 }))?;
    let (x1, y1) = guard_pos(mcp)?;
    Ok((x1 - x0).hypot(y1 - y0))
}

fn leaf(status: &Json) -> &str {
    status["leaf"].as_str().unwrap_or_default()
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "guard", "-p", "engine_mcp"],
    )?;
    let out = out.join("m10");
    let _ = std::fs::remove_dir_all(&out);
    let assets = out.join("assets");
    copy_dir(&root.join("assets"), &assets)?;
    let (mut game, mut mcp) = launch(
        root,
        &out,
        "guard",
        "xtask-m10",
        &[
            "--headless",
            "--offscreen",
            "--size",
            "1280x720",
            "--assets",
            path_str(&assets)?,
        ],
    )?;
    mcp.tool("time_step", &json!({ "frames": 2 }))?;

    let tree = assets.join("ai/guard.bt.ron");
    let original = std::fs::read_to_string(&tree)?;
    let (faster, diff_line) = check_and_diff(&mut mcp, &out, &original)?;

    let slow = walked(&mut mcp)?;
    std::fs::write(&tree, &faster)?;
    std::thread::sleep(Duration::from_millis(1200));
    mcp.tool("time_step", &json!({ "frames": 2 }))?;
    let fast = walked(&mut mcp)?;
    if (slow - 35.0).abs() > 1.0 || (fast - 70.0).abs() > 1.0 {
        bail!("핫 리로드 전후 0.5초 이동: {slow:.1} → {fast:.1} (35 → 70 기대)");
    }

    chase(&mut mcp)?;
    let highlight = view_highlight(&mut mcp, &out)?;

    mcp.tool("engine_exit", &json!({}))?;
    let status = game.0.wait()?;
    if !status.success() {
        bail!("guard 종료 상태 {status}");
    }
    println!(
        "    M10 비헤이비어 트리 (AI): graph_check 오류 0 → 망가진 사본 오류 3 → graph_diff {diff_line} → 핫 리로드 0.5초 이동 {slow:.0} → {fast:.0} → 플레이어 등장: walk(aborted) → follow → 그래프 뷰 UI 스크린숏 강조 픽셀 {highlight}개"
    );
    Ok(())
}

fn check_and_diff(mcp: &mut Mcp, out: &Path, original: &str) -> Result<(String, String)> {
    let clean = mcp.tool("graph_check", &json!({}))?;
    if clean["errors"] != 0 || clean["checked"].as_u64().unwrap_or(0) < 1 {
        bail!("저장소 그래프 검사: {clean}");
    }
    let mut broken = edited(original, "(kind: \"Follow\",", "(kind: \"Folow\",")?;
    broken = edited(
        &broken,
        "params: (seconds: 1.0)",
        "params: (seconds: \"long\")",
    )?;
    broken = edited(
        &broken,
        "(target: \"last_seen\", speed: 110.0)",
        "(target: \"target\", speed: 110.0)",
    )?;
    std::fs::write(out.join("broken.bt.ron"), &broken)?;
    let report = mcp.tool(
        "graph_check",
        &json!({ "path": path_str(&out.join("broken.bt.ron"))? }),
    )?;
    let paths: Vec<&str> = report["files"][0]["issues"]
        .as_array()
        .map_or_else(Vec::new, |a| {
            a.iter().filter_map(|i| i["path"].as_str()).collect()
        });
    if paths
        != [
            "nodes.follow.kind",
            "nodes.go_look.params.target",
            "nodes.pause.params.seconds",
        ]
    {
        bail!("망가진 그래프 검사 결과: {report}");
    }

    let faster = edited(
        original,
        "(target: \"patrol_point\", speed: 70.0)",
        "(target: \"patrol_point\", speed: 140.0)",
    )?;
    std::fs::write(out.join("faster.bt.ron"), &faster)?;
    let diff = mcp.tool(
        "graph_diff",
        &json!({ "a": "ai/guard.bt.ron", "b": path_str(&out.join("faster.bt.ron"))? }),
    )?;
    if diff["text"] != json!(["~ nodes.walk.params.speed: 70.0 → 140.0"]) {
        bail!("graph_diff: {diff}");
    }
    let line = diff["text"][0].as_str().unwrap_or_default().to_owned();
    Ok((faster, line))
}

fn chase(mcp: &mut Mcp) -> Result<()> {
    let status = mcp.tool("bt_status", &json!({ "entity": "Guard" }))?;
    if leaf(&status) != "walk" {
        bail!("순찰 중이어야 함: {status}");
    }
    let (gx, gy) = guard_pos(mcp)?;
    let goal = &status["blackboard"]["patrol_point"];
    let (tx, ty) = (
        goal[0].as_f64().unwrap_or(gx),
        goal[1].as_f64().unwrap_or(gy),
    );
    let len = (tx - gx).hypot(ty - gy).max(1e-6);
    let (px, py) = (gx + (tx - gx) / len * 150.0, gy + (ty - gy) / len * 150.0);
    mcp.tool(
        "component_set",
        &json!({ "entity": "Player", "component": "Transform", "value": { "translation": { "x": px, "y": py } } }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 3 }))?;
    let chase = mcp.tool("bt_status", &json!({ "entity": "Guard", "history": 1 }))?;
    if leaf(&chase) != "follow"
        || chase["nodes"]["walk"] != "aborted"
        || chase["history"][0]["from"] != "walk"
    {
        bail!("추격 전이: {chase}");
    }
    Ok(())
}

fn view_highlight(mcp: &mut Mcp, out: &Path) -> Result<usize> {
    mcp.tool(
        "devtools_graph",
        &json!({ "path": "ai/guard.bt.ron", "entity": "Guard" }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 2 }))?;
    let shot = out.join("graph-view.png");
    shot_after(mcp, &shot, true, "time_step", &json!({ "frames": 1 }))?;
    let pixels = rgba(&shot)?.1;
    let highlight = pixels
        .chunks(4)
        .filter(|p| p[0] > 235 && (190..=230).contains(&p[1]) && p[2] < 100)
        .count();
    if highlight < 200 {
        bail!(
            "그래프 뷰에 실행 강조 픽셀 {highlight}개 (200 이상): {}",
            shot.display()
        );
    }
    Ok(highlight)
}
