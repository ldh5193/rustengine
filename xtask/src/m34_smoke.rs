//! M34 AI 스모크: dodge 타이틀 설정 메뉴의 슬라이더·토글·드롭다운을 명령·마우스·키로 조작해 게임 값과 소리 크기가 따라오는지, 줄바꿈과 UI 입력 차단을 확인한다.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use crate::m15_smoke::connect;
use crate::mcp_smoke::{KillOnDrop, Mcp, exe, wait_for};
use crate::path_str;

fn node(tree: &Value, key: &str) -> Value {
    tree["nodes"]
        .as_array()
        .and_then(|nodes| nodes.iter().find(|n| n["key"] == key))
        .cloned()
        .unwrap_or(Value::Null)
}

fn settings(mcp: &mut Mcp) -> Result<Value> {
    Ok(
        mcp.tool("entity_get", &json!({ "entity": "Settings" }))?["components"]["DodgeSettings"]
            .clone(),
    )
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "dodge", "-p", "engine_mcp"],
    )?;
    let out = out.join("m34");
    let _ = std::fs::remove_dir_all(&out);
    let info = out.join("remote.json");
    let game = Command::new(exe(root, "dodge"))
        .args(["--headless", "--offscreen", "--size", "960x540"])
        .args(["--remote", "0", "--remote-info", path_str(&info)?])
        .args(["--log-dir", path_str(&out.join("logs"))?])
        .args(["--journal-dir", path_str(&out.join("journal"))?])
        .arg("--title")
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("dodge 실행 실패")?;
    let mut game = KillOnDrop(game);
    wait_for(&info, Duration::from_secs(30))?;
    let mut mcp = connect(root, &info, "xtask-m34")?;
    mcp.tool("time_pause", &json!({}))?;
    mcp.tool("time_step", &json!({ "frames": 3 }))?;

    mcp.tool(
        "ui_set",
        &json!({ "node": "title/settings/volume/slider", "number": -12.4 }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 1 }))?;
    let volume = settings(&mut mcp)?["volume_db"].as_f64();
    let audio = mcp.tool("audio_status", &json!({}))?;
    let master = audio["master_db"].as_f64();
    if volume != Some(-12.0) || master != Some(-12.0) {
        bail!("슬라이더 → 설정·소리 크기가 어긋남: 설정 {volume:?}, 소리 {audio}");
    }

    let tree = mcp.tool("ui_tree", &json!({}))?;
    let slider = node(&tree, "title/settings/volume/slider");
    let r = |i: usize| slider["rect"][i].as_f64().unwrap_or_default();
    mcp.tool("input_mouse", &json!({ "x": r(0) + r(2) * 0.75, "y": r(1) + r(3) * 0.5, "button": "Left", "mode": "Press" }))?;
    mcp.tool("time_step", &json!({ "frames": 2 }))?;
    let capture = mcp.tool("input_state", &json!({}))?["capture"].clone();
    mcp.tool(
        "input_mouse",
        &json!({ "button": "Left", "mode": "Release" }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 2 }))?;
    let dragged = settings(&mut mcp)?["volume_db"]
        .as_f64()
        .unwrap_or_default();
    if (dragged + 10.0).abs() > 1.01 || capture["pointer"] != json!(true) {
        bail!("마우스로 슬라이더 75% → -10dB 근처여야 함: {dragged}, 입력 차단 {capture}");
    }

    mcp.tool(
        "ui_click",
        &json!({ "node": "title/settings/shake/toggle" }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 3 }))?;
    let shake = settings(&mut mcp)?["shake"].clone();

    mcp.tool(
        "ui_click",
        &json!({ "node": "title/settings/difficulty/dropdown" }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 3 }))?;
    let opened = mcp.tool("ui_tree", &json!({}))?["open"].clone();
    let shot = out.join("menu.png");
    mcp.tool("render_screenshot", &json!({ "path": path_str(&shot)? }))?;
    mcp.tool("time_step", &json!({ "frames": 1 }))?;
    wait_for(&shot, Duration::from_secs(10))?;
    mcp.tool("input_key", &json!({ "key": "ArrowDown" }))?;
    mcp.tool("time_step", &json!({ "frames": 2 }))?;
    mcp.tool("input_key", &json!({ "key": "Enter" }))?;
    mcp.tool("time_step", &json!({ "frames": 2 }))?;
    let after = mcp.tool("ui_tree", &json!({}))?;
    let difficulty = settings(&mut mcp)?["difficulty"].clone();
    let picked = node(&after, "title/settings/difficulty/dropdown")["value"]["text"].clone();
    if shake != json!(false)
        || opened != json!("title/settings/difficulty/dropdown")
        || difficulty != json!(2)
        || after["open"] != Value::Null
    {
        bail!(
            "토글·드롭다운이 어긋남: 흔들림 {shake}, 펼침 {opened}, 난이도 {difficulty} ({picked}), 닫힘 {}",
            after["open"]
        );
    }

    let wrapped = node(&after, "title/help/6")["rect"][3]
        .as_f64()
        .unwrap_or_default();
    let line = node(&after, "title/help/1")["rect"][3]
        .as_f64()
        .unwrap_or(1.0);
    mcp.tool("engine_exit", &json!({}))?;
    let _ = game.0.wait();
    if wrapped < line * 2.5 {
        bail!("긴 도움말이 줄바꿈되지 않음: 높이 {wrapped} (한 줄 {line})");
    }
    println!(
        "    M34 게임 UI 완성 (AI, dodge 타이틀): ui_set 슬라이더 -12.4 → 눈금 -12 dB (설정·audio master_db 같음) → 마우스 75% 끌기 → {dragged} dB, 끄는 동안 게임 마우스 입력 차단 → 토글 클릭 → 흔들림 {shake} → 드롭다운 클릭 펼침 → ↓·Enter → 난이도 {difficulty} ({picked}) → 줄바꿈 도움말 높이 {wrapped:.0}px (한 줄 {line:.0}px)"
    );
    Ok(())
}
