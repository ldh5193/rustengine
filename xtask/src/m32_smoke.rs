//! M32 AI 스모크: dodge 타이틀 메뉴를 게임패드·글자 입력·휠로만 다룬다 (포커스 이동, 이름 입력 → 바인딩, 스크롤, South로 시작).

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value as Json, json};

use crate::m15_smoke::connect;
use crate::mcp_smoke::{KillOnDrop, Mcp, exe, wait_for};
use crate::path_str;

fn node(tree: &Json, key: &str) -> Json {
    tree["nodes"]
        .as_array()
        .and_then(|n| n.iter().find(|n| n["key"] == key))
        .cloned()
        .unwrap_or_default()
}

fn pad(mcp: &mut Mcp, button: &str) -> Result<Json> {
    mcp.tool("input_gamepad", &json!({ "button": button }))?;
    mcp.tool("time_step", &json!({ "frames": 2 }))?;
    mcp.tool("ui_tree", &json!({}))
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "dodge", "-p", "engine_mcp"],
    )?;
    let out = out.join("m32");
    let _ = std::fs::remove_dir_all(&out);
    let info = out.join("remote.json");
    let game = Command::new(exe(root, "dodge"))
        .args(["--headless", "--offscreen", "--size", "1280x720", "--title"])
        .args(["--remote", "0", "--remote-info", path_str(&info)?])
        .args(["--log-dir", path_str(&out.join("logs"))?])
        .args(["--journal-dir", path_str(&out.join("journal"))?])
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("dodge 실행 실패")?;
    let mut game = KillOnDrop(game);
    wait_for(&info, Duration::from_secs(30))?;
    let mut mcp = connect(root, &info, "xtask-m32")?;
    mcp.tool("time_pause", &json!({}))?;
    mcp.tool("time_step", &json!({ "frames": 3 }))?;
    let start = mcp.tool("ui_tree", &json!({}))?["focused"].clone();
    let up = pad(&mut mcp, "DPadUp")?["focused"].clone();

    mcp.tool(
        "ui_type",
        &json!({ "node": "title/name_input", "text": "에이아이", "submit": true }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 3 }))?;
    let tree = mcp.tool("ui_tree", &json!({}))?;
    let hello = node(&tree, "title/hello")["text"].clone();

    let help = node(&tree, "title/help")["rect"].clone();
    let at = |i: usize| {
        help[i].as_f64().unwrap_or_default() + help[i + 2].as_f64().unwrap_or_default() / 2.0
    };
    let top = node(&tree, "title/help/1")["rect"][1]
        .as_f64()
        .unwrap_or_default();
    mcp.tool(
        "input_mouse",
        &json!({ "x": at(0), "y": at(1), "wheel": -1.0 }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 2 }))?;
    let scrolled = node(&mcp.tool("ui_tree", &json!({}))?, "title/help/1")["rect"][1]
        .as_f64()
        .unwrap_or_default();
    let shot = out.join("title.png");
    mcp.tool("render_screenshot", &json!({ "path": path_str(&shot)? }))?;
    mcp.tool("time_step", &json!({ "frames": 1 }))?;
    wait_for(&shot, Duration::from_secs(10))?;

    let down = pad(&mut mcp, "DPadDown")?["focused"].clone();
    pad(&mut mcp, "South")?;
    mcp.tool("time_step", &json!({ "frames": 3 }))?;
    let state = mcp.tool("state_get", &json!({}))?["current"].clone();
    mcp.tool("engine_exit", &json!({}))?;
    let _ = game.0.wait();

    if start != "title/start"
        || up != "title/name_input"
        || hello != "어서 와요, 에이아이"
        || scrolled >= top
        || down != "title/start"
        || state != "play"
    {
        bail!(
            "메뉴 조작이 어긋남: 처음 {start}, 위 {up}, 인사 {hello}, 도움말 {top} → {scrolled}, 아래 {down}, 상태 {state}"
        );
    }
    println!(
        "    M32 게임 UI 확장 (AI): 포커스 {start} → 패드 위 {up} → ui_type '에이아이'+Enter → {hello} → 휠 도움말 y {top:.0} → {scrolled:.0} (잘림) → 패드 아래 {down} → South → 상태 {state}"
    );
    Ok(())
}
