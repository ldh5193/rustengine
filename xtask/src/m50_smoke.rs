//! M50 AI 스모크: 에디터 3D 뷰에서 지형 표면 피킹, 지형 붓, 화면 점 아래 표면에 모델 놓기, 저장 때 높이 맵 PNG까지 쓰는지 확인한다.

use std::path::Path;
use std::time::Duration;

use anyhow::{Result, bail};
use serde_json::{Value, json};

use crate::path_str;
use crate::smoke_util::{Remote, copy_dir, game, spawn_remote};

fn translation_y(state: &Value) -> f64 {
    let text = state["components"]["Transform"]
        .as_str()
        .unwrap_or_default();
    text.split("y:")
        .nth(1)
        .and_then(|s| s.split([',', ')']).next())
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(f64::NAN)
}

/// 에디터 화면 크기 (기본값과 다르게: 화면 좌표가 실제 크기를 따르는지 본다).
const SCREEN: &str = "1000x600";
/// 카메라가 보는 축 위의 점이 놓일 화면 x (가로 가운데).
const CENTRE_X: f64 = 500.0;

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &[
            "build",
            "--quiet",
            "-p",
            "engine_editor",
            "-p",
            "third_person",
            "-p",
            "engine_mcp",
        ],
    )?;
    let out = out.join("m50");
    let _ = std::fs::remove_dir_all(&out);
    let assets = out.join("assets");
    copy_dir(&root.join("assets"), &assets)?;
    let before = std::fs::read(assets.join("terrain/valley_height.png")).unwrap_or_default();
    let mut editor = game(root, "rengine-editor");
    editor
        .args(["--headless", "--offscreen", "--size", SCREEN])
        .args(["--assets", path_str(&assets)?])
        .args(["--game", "third_person", "--schema-refresh"])
        .args(["--scene", "scenes/terrain.scene.ron"]);
    let remote = Remote {
        timeout: Duration::from_secs(120),
        ..Remote::new("xtask-m50")
    };
    let (mut editor, mut mcp) = spawn_remote(&mut editor, root, &out, &remote)?;
    mcp.tool(
        "editor_view",
        &json!({ "mode": "3d", "x": 0.0, "y": 0.0, "z": 0.0, "distance": 40.0, "yaw": 0.0, "pitch": -50.0 }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 5 }))?;
    let centre = mcp.tool("editor_pick", &json!({ "at": [0.0, 2.4, 0.0] }))?;
    let point = centre["point"].clone();
    let px = point[0].as_f64().unwrap_or(f64::NAN);
    let pz = point[2].as_f64().unwrap_or(f64::NAN);
    let ground = point[1].as_f64().unwrap_or(f64::NAN);
    mcp.tool("editor_select", &json!({ "key": "terrain" }))?;
    let mut raised = Value::Null;
    for _ in 0..10 {
        raised = mcp.tool(
            "editor_terrain",
            &json!({ "mode": "raise", "x": px, "z": pz, "radius": 6.0, "amount": 0.5 }),
        )?;
    }
    mcp.tool("time_step", &json!({ "frames": 3 }))?;
    let screen = centre["screen"].clone();
    let again = mcp.tool(
        "terrain_height",
        &json!({ "entity": "Valley", "x": px, "z": pz }),
    )?;
    let placed = mcp.tool(
        "editor_place",
        &json!({ "asset": "models/lantern.gltf", "screen_x": screen[0], "screen_y": screen[1] }),
    )?;
    let state = mcp.tool("editor_state", &json!({}))?;
    let key = state["selected"].as_str().unwrap_or_default().to_owned();
    let lantern = mcp.tool("editor_state", &json!({ "entity": key }))?;
    mcp.tool("editor_save", &json!({}))?;
    mcp.tool("time_step", &json!({ "frames": 3 }))?;
    let log = mcp.tool("editor_state", &json!({}))?["log"].clone();
    mcp.tool("engine_exit", &json!({}))?;
    let _ = editor.0.wait();
    let after = std::fs::read(assets.join("terrain/valley_height.png")).unwrap_or_default();
    let top = raised["height"].as_f64().unwrap_or(f64::NAN);
    let surface = again["height"].as_f64().unwrap_or(f64::NAN);
    let lantern_y = translation_y(&lantern);
    if centre["key"] != json!("terrain")
        || (ground - 2.4).abs() > 0.3
        || (top - ground - 5.0).abs() > 0.3
        || (surface - top).abs() > 0.5
        || lantern_y > top + 0.05
        || lantern_y < ground + 0.5
        || after == before
        || (screen[0].as_f64().unwrap_or(f64::NAN) - CENTRE_X).abs() > 1.0
    {
        let _ = placed;
        bail!(
            "에디터 3D 도구가 어긋남: 피킹 {centre}, 붓 {raised}, 높이 {again}, 놓은 것 {}, 로그 {log}, 높이 맵 바뀜 {}",
            lantern["components"]["Transform"],
            after != before
        );
    }
    println!(
        "    M50 3D 에디터 (AI, terrain 장면): editor_pick 지형 표면 y {ground:.2} → editor_terrain raise ×10 (+0.5 m): {top:.2} → terrain_height {surface:.2} → editor_place lantern.gltf 같은 화면 점 → 언덕 비탈 y {lantern_y:.2} → editor_save 높이 맵 PNG 갱신"
    );
    Ok(())
}
