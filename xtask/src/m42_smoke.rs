//! M42 AI 스모크: Aseprite JSON에서 시트를 만들고, 에디터 명령으로 타일 사각형·채우기·Undo·시트 클립 저장·에셋 미리 보기를 하는지 확인한다.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::json;

use crate::m15_smoke::{connect, copy_dir};
use crate::mcp_smoke::{KillOnDrop, exe, wait_for};
use crate::path_str;

const ASEPRITE: &str = r#"{"frames": [
 {"filename": "a 0", "frame": {"x": 0, "y": 0, "w": 16, "h": 16}, "duration": 100},
 {"filename": "a 1", "frame": {"x": 16, "y": 0, "w": 16, "h": 16}, "duration": 100},
 {"filename": "a 2", "frame": {"x": 32, "y": 0, "w": 16, "h": 16}, "duration": 200},
 {"filename": "a 3", "frame": {"x": 48, "y": 0, "w": 16, "h": 16}, "duration": 100}],
 "meta": {"image": "ship.png", "size": {"w": 64, "h": 16},
  "frameTags": [{"name": "idle", "from": 0, "to": 1, "direction": "forward"}, {"name": "boost", "from": 1, "to": 3, "direction": "pingpong"}]}}"#;

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &[
            "build",
            "--quiet",
            "-p",
            "engine_editor",
            "-p",
            "engine_cli",
            "-p",
            "engine_mcp",
        ],
    )?;
    let out = out.join("m42");
    let _ = std::fs::remove_dir_all(&out);
    let assets = out.join("assets");
    copy_dir(&root.join("assets"), &assets)?;
    import_aseprite(root, &assets)?;

    let info = out.join("remote.json");
    let editor = Command::new(exe(root, "rengine-editor"))
        .args([
            "--headless",
            "--offscreen",
            "--remote",
            "0",
            "--remote-info",
            path_str(&info)?,
        ])
        .args([
            "--assets",
            path_str(&assets)?,
            "--game",
            "tiles",
            "--schema-refresh",
            "--scene",
            "scenes/tiles.scene.ron",
        ])
        .args(["--log-dir", path_str(&out.join("logs"))?])
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("에디터 실행 실패")?;
    let mut editor = KillOnDrop(editor);
    wait_for(&info, Duration::from_secs(60))?;
    let mut mcp = connect(root, &info, "xtask-m42")?;
    let rect = mcp.tool(
        "editor_tile_fill",
        &json!({ "key": "level", "x": 1, "y": 1, "w": 3, "h": 2, "tile": "#" }),
    )?;
    let fill = mcp.tool(
        "editor_tile_fill",
        &json!({ "key": "level", "x": 1, "y": 1, "mode": "fill", "tile": "=" }),
    )?;
    let undo = mcp.tool("editor_undo", &json!({}))?;
    let clip = mcp.tool(
        "editor_sheet_clip",
        &json!({ "path": "images/ship.sheet.ron", "name": "spin", "frames": [0, 1, 2, 3], "fps": 12.0 }),
    )?;
    let preview = mcp.tool(
        "editor_preview",
        &json!({ "path": "effects/kill.particle.ron" }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 10 }))?;
    let particles = mcp.tool("particle_stats", &json!({}))?;
    mcp.tool("engine_exit", &json!({}))?;
    let _ = editor.0.wait();
    let saved = std::fs::read_to_string(assets.join("images/ship.sheet.ron")).unwrap_or_default();
    let alive = particles["alive"]
        .as_u64()
        .or_else(|| particles["total"].as_u64())
        .unwrap_or(0);
    if rect["cells"] != json!(6)
        || fill["cells"].as_u64().unwrap_or(0) < 6
        || undo["undo"].as_array().map_or(0, Vec::len) == 0
        || !saved.contains("spin")
        || clip["clips"]
            .as_array()
            .is_none_or(|c| !c.iter().any(|c| c["name"] == "spin"))
        || preview["entity"].is_null()
        || alive == 0
    {
        bail!(
            "에디터 도구가 어긋남:\n 사각형 {}\n 채우기 {}\n 클립 {clip}\n 미리 보기 {preview}\n 입자 {particles}",
            rect["cells"],
            fill["cells"]
        );
    }
    println!(
        "    M42 2D 제작 도구 (AI): Aseprite JSON → 시트 (idle·boost PingPong) → editor_tile_fill 사각형 3×2 = 6칸, 채우기 {}칸, Undo → editor_sheet_clip spin 저장 → editor_preview kill.particle.ron 입자 {alive}개",
        fill["cells"]
    );
    Ok(())
}

/// Aseprite JSON을 `rengine asset import-aseprite`로 시트로 바꾼다.
fn import_aseprite(root: &Path, assets: &Path) -> Result<()> {
    std::fs::write(assets.join("images/ship_export.json"), ASEPRITE)?;
    let cli = Command::new(exe(root, "rengine"))
        .args([
            "asset",
            "import-aseprite",
            path_str(&assets.join("images/ship_export.json"))?,
        ])
        .args(["--assets", path_str(assets)?])
        .output()
        .context("rengine 실행 실패")?;
    let sheet_text =
        std::fs::read_to_string(assets.join("images/ship_export.sheet.ron")).unwrap_or_default();
    if !cli.status.success() || !sheet_text.contains("boost") || !sheet_text.contains("PingPong") {
        bail!(
            "Aseprite 가져오기 실패: {}\n{sheet_text}",
            String::from_utf8_lossy(&cli.stderr)
        );
    }
    Ok(())
}
