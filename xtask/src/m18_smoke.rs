//! M18 AI 스모크: MCP로 에디터 다중 선택·다중 편집과 패널 배치 저장을 확인한다.

use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value as Json, json};

use crate::mcp_smoke::{KillOnDrop, Mcp};
use crate::path_str;
use crate::smoke_util::{Remote, copy_dir, game, spawn_remote, wait_state};

fn speed(mcp: &mut Mcp, key: &str) -> Result<Option<f64>> {
    let state = mcp.tool("editor_state", &json!({ "entity": key }))?;
    let ron = state["components"]["Chaser"]
        .as_str()
        .with_context(|| format!("{key}.Chaser 없음: {state}"))?;
    let rest = &ron[ron.find("speed:").context("speed")? + 6..];
    let end = rest.find([',', ')']).context("speed 끝")?;
    Ok(rest[..end].trim().parse().ok())
}

fn count(state: &Json, field: &str) -> usize {
    state[field].as_array().map_or(0, Vec::len)
}

struct Editor {
    _process: KillOnDrop,
    mcp: Mcp,
}

fn launch(root: &Path, out: &Path, assets: &Path, run: &str) -> Result<Editor> {
    let mut editor = game(root, "rengine-editor");
    editor
        .args(["--headless", "--offscreen", "--size", "1280x720"])
        .args(["--game", "dodge", "--scene", "scenes/dodge.scene.ron"])
        .args(["--assets", path_str(assets)?]);
    let (info, client) = (format!("{run}.json"), format!("xtask-m18-{run}"));
    let remote = Remote {
        info: &info,
        ..Remote::new(&client)
    };
    let (process, mut mcp) = spawn_remote(&mut editor, root, out, &remote)?;
    wait_state(&mut mcp, "dodge 열기", Duration::from_secs(180), |s| {
        s["log"].as_array().is_some_and(|l| {
            l.iter().any(|x| {
                x.as_str().is_some_and(|x| {
                    x.starts_with("게임 스키마 갱신:") || x.starts_with("게임 스키마 최신")
                })
            })
        }) && count(s, "entities") == 14
    })?;
    Ok(Editor {
        _process: process,
        mcp,
    })
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &[
            "build",
            "--quiet",
            "-p",
            "engine_editor",
            "-p",
            "engine_mcp",
            "-p",
            "dodge",
        ],
    )?;
    let out = out.join("m18");
    let _ = std::fs::remove_dir_all(&out);
    let assets = out.join("assets");
    copy_dir(&root.join("assets"), &assets)?;
    let mut editor = launch(root, &out, &assets, "first")?;
    let mcp = &mut editor.mcp;

    let selected = mcp.tool(
        "editor_select",
        &json!({ "keys": ["slime_a", "slime_b", "ghost"] }),
    )?;
    if count(&selected, "selection") != 3 {
        bail!("선택 3개가 아님: {}", selected["selection"]);
    }
    let undo_before = count(&mcp.tool("editor_state", &json!({}))?, "undo");
    mcp.tool(
        "editor_set",
        &json!({ "key": "slime_a", "component": "Chaser", "value": "(speed: 50.0)", "selection": true }),
    )?;
    let speeds = [
        speed(mcp, "slime_a")?,
        speed(mcp, "slime_b")?,
        speed(mcp, "ghost")?,
    ];
    let state = mcp.tool("editor_state", &json!({ "entity": "slime_b" }))?;
    if speeds != [Some(50.0); 3]
        || count(&state, "undo") != undo_before + 1
        || !state["prefab"]["overridden"].to_string().contains("Chaser")
    {
        bail!(
            "다중 편집 결과가 다름: {speeds:?}, undo {}, {}",
            count(&state, "undo"),
            state["prefab"]
        );
    }
    mcp.tool("editor_undo", &json!({}))?;
    let undone = [
        speed(mcp, "slime_a")?,
        speed(mcp, "slime_b")?,
        speed(mcp, "ghost")?,
    ];
    if undone != [Some(18.0), Some(14.0), Some(22.0)] {
        bail!("Undo 한 번에 셋이 돌아오지 않음: {undone:?}");
    }

    mcp.tool(
        "editor_select",
        &json!({ "keys": ["slime_a", "slime_b", "ghost"] }),
    )?;
    let duplicated = mcp.tool("editor_duplicate", &json!({}))?;
    let copies = duplicated["selection"].clone();
    if count(&duplicated, "entities") != 17 || count(&duplicated, "selection") != 3 {
        bail!(
            "복제 결과가 다름: 엔티티 {}, 선택 {copies}",
            count(&duplicated, "entities")
        );
    }
    let deleted = mcp.tool("editor_delete", &json!({}))?;
    if count(&deleted, "entities") != 14 {
        bail!(
            "선택한 복제본 지우기 실패: 엔티티 {}",
            count(&deleted, "entities")
        );
    }

    mcp.tool("editor_select", &json!({ "key": "coin_1", "toggle": true }))?;
    mcp.tool("editor_select", &json!({ "key": "coin_2", "toggle": true }))?;
    let toggled = mcp.tool("editor_select", &json!({ "key": "coin_1", "toggle": true }))?;
    if toggled["selection"] != json!(["coin_2"]) {
        bail!("Ctrl 선택 결과가 다름: {}", toggled["selection"]);
    }

    let original = mcp.tool("editor_state", &json!({}))?["layout"].clone();
    let wanted = json!({ "left": 300.0, "right": 260.0, "bottom": 220.0 });
    mcp.tool("editor_layout", &wanted)?;
    mcp.tool("engine_exit", &json!({}))?;
    drop(editor);
    let mut again = launch(root, &out, &assets, "second")?;
    let restored = again.mcp.tool("editor_state", &json!({}))?["layout"].clone();
    again.mcp.tool("editor_layout", &original)?;
    again.mcp.tool("engine_exit", &json!({}))?;
    if restored != wanted {
        bail!("다시 띄운 에디터의 배치가 다름: {restored} (바란 것 {wanted})");
    }

    println!(
        "    M18 에디터 다중 선택 (AI): 3개 선택 → Chaser 속도 50 한 번에 (Undo 한 칸에 18·14·22로) → 복제 3 (선택 = {copies}) → 한 번에 지우기 → Ctrl 넣고 빼기 → 패널 배치 {wanted} 저장 → 다시 띄워도 같음"
    );
    Ok(())
}
