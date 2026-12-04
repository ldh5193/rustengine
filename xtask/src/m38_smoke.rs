//! M38 AI 스모크: dodge 타이틀에서 시작을 누르면 페이드 아웃 → 로딩 화면 → 게임 씬 → 페이드 인이 프레임별로 일어나는지, 옛 버전 저장이 고쳐져 읽히는지 확인한다.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::json;

use crate::m15_smoke::connect;
use crate::mcp_smoke::{KillOnDrop, exe, wait_for};
use crate::path_str;

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "dodge", "-p", "engine_mcp"],
    )?;
    let out = out.join("m38");
    let _ = std::fs::remove_dir_all(&out);
    let info = out.join("remote.json");
    let logs = out.join("logs");
    let game = Command::new(exe(root, "dodge"))
        .args(["--headless", "--offscreen", "--size", "960x540", "--title"])
        .args(["--remote", "0", "--remote-info", path_str(&info)?])
        .args(["--log-dir", path_str(&logs)?])
        .args(["--journal-dir", path_str(&out.join("journal"))?])
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("dodge 실행 실패")?;
    let mut game = KillOnDrop(game);
    wait_for(&info, Duration::from_secs(30))?;
    let mut mcp = connect(root, &info, "xtask-m38")?;
    mcp.tool("time_pause", &json!({}))?;
    mcp.tool("time_step", &json!({ "frames": 3 }))?;
    mcp.tool("ui_click", &json!({ "node": "title/start" }))?;
    let mut phases: Vec<String> = Vec::new();
    let mut peak = 0.0_f64;
    let mut loading_text = None;
    let mut finished = None;
    for frame in 0..120 {
        mcp.tool("time_step", &json!({ "frames": 1 }))?;
        let status = mcp.tool("scene_status", &json!({}))?;
        peak = peak.max(status["fade"].as_f64().unwrap_or_default());
        if let Some(phase) = status["loading"]["phase"].as_str()
            && phases.last().map(String::as_str) != Some(phase)
        {
            phases.push(phase.to_owned());
        }
        if loading_text.is_none()
            && status["loading"]["phase"] != json!("fade_out")
            && !status["loading"].is_null()
        {
            let tree = mcp.tool("ui_tree", &json!({}))?;
            loading_text = tree["nodes"]
                .as_array()
                .and_then(|n| n.iter().find(|n| n["key"] == "loading/text"))
                .map(|n| n["text"].clone());
        }
        if !phases.is_empty() && status["loading"].is_null() {
            finished = Some((frame, status));
            break;
        }
    }
    let Some((frames, status)) = finished else {
        bail!("씬 바꾸기가 끝나지 않음: 단계 {phases:?}");
    };
    let expected = ["fade_out", "reading", "preloading", "fade_in"];
    let in_order = expected
        .iter()
        .filter(|p| phases.iter().any(|q| q == *p))
        .count();
    if peak < 0.99
        || in_order < 3
        || phases.first().map(String::as_str) != Some("fade_out")
        || phases.last().map(String::as_str) != Some("fade_in")
        || status["current"] != json!("scenes/dodge.scene.ron")
        || status["fade"].as_f64().unwrap_or(1.0) > 0.0
        || loading_text.is_none()
    {
        bail!(
            "전환이 어긋남: 단계 {phases:?}, 최대 페이드 {peak}, 로딩 글자 {loading_text:?}, 끝 {status}"
        );
    }

    let saves = out.join("saves");
    std::fs::create_dir_all(&saves)?;
    std::fs::write(
        saves.join("old.save.ron"),
        "(format: 1, entities: {\"settings\": (components: {\"DodgeSettings\": (volume: -18.0, shake: false, difficulty: 2), \"Name\": (\"Settings\"), \"Persistent\": (), \"Saved\": ()})})",
    )?;
    let read = mcp.tool("save_read", &json!({ "slot": "old" }))?;
    let settings =
        mcp.tool("entity_get", &json!({ "entity": "Settings" }))?["components"]["DodgeSettings"]
            .clone();
    mcp.tool("engine_exit", &json!({}))?;
    let _ = game.0.wait();
    if read["version"] != json!(1)
        || read["migrated"] != json!(1)
        || settings["volume_db"] != json!(-18.0)
    {
        bail!("옛 저장 고치기가 어긋남: {read}, 설정 {settings}");
    }
    println!(
        "    M38 씬 전환 (AI, dodge): 시작 → {phases:?} ({frames}프레임, 최대 페이드 {peak:.2}, 로딩 화면 {}) → dodge.scene.ron, 페이드 0 → 버전 1 저장 읽기 → 버전 2로 고침 (volume → volume_db {})",
        loading_text.unwrap_or_default(),
        settings["volume_db"]
    );
    Ok(())
}
