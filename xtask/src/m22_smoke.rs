//! M22 AI 스모크: dodge를 타이틀부터 띄워 버튼으로 흐름을 끝까지 돌고 저장 슬롯을 왕복한다.

use std::path::Path;

use anyhow::{Result, bail};
use serde_json::{Value as Json, json};

use crate::mcp_smoke::Mcp;
use crate::smoke_util::launch;

fn state(mcp: &mut Mcp) -> Result<String> {
    Ok(mcp.tool("state_get", &json!({}))?["current"]
        .as_str()
        .unwrap_or_default()
        .to_owned())
}

fn has_node(mcp: &mut Mcp, key: &str) -> Result<bool> {
    let tree = mcp.tool("ui_tree", &json!({}))?;
    Ok(tree["nodes"]
        .as_array()
        .is_some_and(|nodes| nodes.iter().any(|n| n["key"] == key)))
}

fn click(mcp: &mut Mcp, node: &str) -> Result<()> {
    mcp.tool("ui_click", &json!({ "node": node }))?;
    mcp.tool("time_step", &json!({ "frames": 4 }))?;
    Ok(())
}

fn player(mcp: &mut Mcp, field: &str) -> Result<Json> {
    Ok(
        mcp.tool("entity_get", &json!({ "entity": "Player" }))?["components"]["Player"][field]
            .clone(),
    )
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "dodge", "-p", "engine_mcp"],
    )?;
    let out = out.join("m22");
    let _ = std::fs::remove_dir_all(&out);
    let (mut game, mut mcp) = launch(
        root,
        &out,
        "dodge",
        "xtask-m22",
        &["--headless", "--offscreen", "--size", "960x540", "--title"],
    )?;
    mcp.tool("time_step", &json!({ "frames": 2 }))?;

    let title = state(&mut mcp)?;
    if title != "title" || !has_node(&mut mcp, "title/start")? {
        bail!("타이틀로 시작하지 않음: 상태 `{title}`");
    }
    click(&mut mcp, "title/start")?;
    let mut scene = mcp.tool("scene_status", &json!({}))?;
    for _ in 0..120 {
        if scene["loading"].is_null() && scene["current"] == "scenes/dodge.scene.ron" {
            break;
        }
        mcp.tool("time_step", &json!({ "frames": 1 }))?;
        scene = mcp.tool("scene_status", &json!({}))?;
    }
    if state(&mut mcp)? != "play" || scene["current"] != "scenes/dodge.scene.ron" {
        bail!("시작 버튼 뒤 게임이 아님: {scene}");
    }

    mcp.tool(
        "component_set",
        &json!({ "entity": "Player", "component": "Player", "path": "coins", "value": 4 }),
    )?;
    let saved = mcp.tool("save_write", &json!({ "slot": "smoke" }))?;
    mcp.tool(
        "component_set",
        &json!({ "entity": "Player", "component": "Player", "path": "hits", "value": 10 }),
    )?;
    mcp.tool("time_step", &json!({ "frames": 3 }))?;
    if state(&mut mcp)? != "over" || !has_node(&mut mcp, "over/again")? {
        bail!("피격 10 = 게임 오버가 아님");
    }
    click(&mut mcp, "over/again")?;
    let (again, hits, coins) = (
        state(&mut mcp)?,
        player(&mut mcp, "hits")?,
        player(&mut mcp, "coins")?,
    );
    if again != "play" || hits != 0 || coins != 0 || has_node(&mut mcp, "over/again")? {
        bail!("다시 버튼 결과가 다름: 상태 {again}, 피격 {hits}, 동전 {coins}");
    }
    let read = mcp.tool("save_read", &json!({ "slot": "smoke" }))?;
    let restored = player(&mut mcp, "coins")?;
    let slots = mcp.tool("save_list", &json!({}))?;
    if restored != 4 || !slots["slots"].to_string().contains("smoke") {
        bail!("저장 슬롯 왕복 실패: {saved} → {read}, 동전 {restored}, 슬롯 {slots}");
    }

    mcp.tool("engine_exit", &json!({}))?;
    let _ = game.0.wait();
    println!(
        "    M22 게임 흐름 (AI): 상태 title → ui_click 시작 → play (scenes/dodge.scene.ron) → 동전 4 저장 (엔티티 {}) → 피격 10 → over + 결과 창 → ui_click 다시 → play·피격 0·동전 0 → save_read → 동전 {restored}",
        saved["entities"]
    );
    Ok(())
}
