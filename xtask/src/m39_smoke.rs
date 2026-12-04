//! M39 AI 스모크: dodge 타이틀을 언어 드롭다운으로 영어로 바꾸면 `{@키}` 글자가 바뀌고, 빠진 키 없이 표가 맞는지 확인한다.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use crate::m15_smoke::connect;
use crate::mcp_smoke::{KillOnDrop, Mcp, exe, wait_for};
use crate::path_str;

fn texts(mcp: &mut Mcp) -> Result<(Value, Value, Value)> {
    let tree = mcp.tool("ui_tree", &json!({}))?;
    let get = |key: &str| {
        tree["nodes"]
            .as_array()
            .and_then(|n| n.iter().find(|n| n["key"] == key))
            .map_or(Value::Null, |n| n["text"].clone())
    };
    Ok((
        get("title/start"),
        get("title/settings/difficulty/dropdown"),
        tree["errors"].clone(),
    ))
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "dodge", "-p", "engine_mcp"],
    )?;
    let out = out.join("m39");
    let _ = std::fs::remove_dir_all(&out);
    let info = out.join("remote.json");
    let game = Command::new(exe(root, "dodge"))
        .args([
            "--headless",
            "--title",
            "--remote",
            "0",
            "--remote-info",
            path_str(&info)?,
        ])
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
    let mut mcp = connect(root, &info, "xtask-m39")?;
    mcp.tool("time_pause", &json!({}))?;
    mcp.tool("time_step", &json!({ "frames": 3 }))?;
    let korean = texts(&mut mcp)?;
    mcp.tool(
        "ui_set",
        &json!({ "node": "title/settings/language/dropdown", "option": "English" }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 2 }))?;
    let english = texts(&mut mcp)?;
    let status = mcp.tool("locale_status", &json!({}))?;
    mcp.tool("engine_exit", &json!({}))?;
    let _ = game.0.wait();
    let tables = status["tables"].as_array().map_or(0, Vec::len);
    if korean.0 != json!("시작")
        || korean.1 != json!("보통")
        || english.0 != json!("Start")
        || english.1 != json!("Normal")
        || status["locale"] != json!("en")
        || status["missing"].as_array().is_none_or(|m| !m.is_empty())
        || english.2.as_array().is_none_or(|e| !e.is_empty())
        || tables != 2
    {
        bail!("다국어가 어긋남: 한국어 {korean:?}, 영어 {english:?}, 상태 {status}");
    }
    println!(
        "    M39 다국어 (AI, dodge 타이틀): 시작 {} / 난이도 {} → 언어 드롭다운 English → {} / {}, 로캘 en, 표 {tables}개, 빠진 키 0",
        korean.0, korean.1, english.0, english.1
    );
    Ok(())
}
