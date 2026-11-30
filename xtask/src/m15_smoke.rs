//! M15 AI 쪽 확인: 프리팹을 MCP로 다룬다 — 놓기·덮어쓰기·되돌리기·만들기, 프리팹 수정이 모든 인스턴스에, Play까지.
//!
//! ```text
//! rengine-editor --assets <에셋 사본> --game dodge  ◄── engine_mcp ◄── 이 테스트 (= AI 에이전트)
//!   ① dodge 열기 → slime_a = 프리팹 인스턴스 (Sprite는 프리팹에서, Chaser·Name·Transform은 덮어쓰기)
//!   ② slime 프리팹 놓기 (60, -30) → 위치 x·y만 덮어씀 (프리팹의 z 1.0 유지)
//!   ③ slime_b 속도 99 → 되돌리기 → 프리팹 값 16
//!   ④ player를 프리팹으로 만들기 → player/flame은 프리팹 안 엔티티 (지우기 거부)
//!   ⑤ 저장 → 안 바꾼 인스턴스 줄은 그대로, rengine asset check 통과 (프리팹을 펼쳐 스키마 검사)
//!   ⑥ 프리팹 파일 수정(속도 40) → 다시 열기 → 덮어쓰지 않은 인스턴스만 40, 덮어쓴 slime_a는 18
//!   ⑦ Play → 게임도 사본 에셋의 프리팹으로 펼침 (slime_b 속도 40, player/flame 있음) → Stop
//! ```

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde_json::{Value as Json, json};

use crate::mcp_smoke::{KillOnDrop, Mcp, exe, start_bridge, wait_for};
use crate::path_str;

pub(crate) fn connect(root: &Path, info: &Path, name: &str) -> Result<Mcp> {
    let mut mcp = start_bridge(root, info)?;
    mcp.request(
        "initialize",
        &json!({ "protocolVersion": "2025-06-18", "capabilities": {},
                 "clientInfo": { "name": name, "version": "0" } }),
    )?;
    mcp.notify("notifications/initialized")?;
    Ok(mcp)
}

pub(crate) fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

pub(crate) fn wait_state(
    mcp: &mut Mcp,
    what: &str,
    timeout: Duration,
    done: impl Fn(&Json) -> bool,
) -> Result<Json> {
    let started = Instant::now();
    loop {
        let state = mcp.tool("editor_state", &json!({}))?;
        if done(&state) {
            return Ok(state);
        }
        if started.elapsed() > timeout {
            bail!("{what}: {timeout:?} 안에 되지 않음 — {state}");
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// `editor_state {"entity": key}`의 컴포넌트 RON 한 줄.
fn component(mcp: &mut Mcp, key: &str, name: &str) -> Result<(String, Json)> {
    let state = mcp.tool("editor_state", &json!({ "entity": key }))?;
    let ron = state["components"][name]
        .as_str()
        .with_context(|| format!("{key}.{name} 없음: {state}"))?
        .to_owned();
    Ok((ron, state))
}

fn speed(ron: &str) -> Option<f64> {
    let rest = &ron[ron.find("speed:")? + 6..];
    let end = rest.find([',', ')'])?;
    rest[..end].trim().parse().ok()
}

#[expect(clippy::too_many_lines, reason = "시나리오 한 편")]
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
            "engine_cli",
            "-p",
            "dodge",
        ],
    )?;
    let out = out.join("m15");
    let _ = std::fs::remove_dir_all(&out);
    let assets = out.join("assets");
    copy_dir(&root.join("assets"), &assets)?;
    let info = out.join("remote.json");
    let editor = Command::new(exe(root, "rengine-editor"))
        .args(["--headless", "--offscreen", "--size", "1280x720"])
        .args(["--game", "dodge", "--scene", "scenes/dodge.scene.ron"])
        .args(["--assets", path_str(&assets)?])
        .args(["--remote", "0", "--remote-info", path_str(&info)?])
        .args(["--log-dir", path_str(&out.join("logs"))?])
        .args(["--journal-dir", path_str(&out.join("journal"))?])
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("rengine-editor 실행 실패")?;
    let mut editor = KillOnDrop(editor);
    wait_for(&info, Duration::from_secs(30))?;
    let mut mcp = connect(root, &info, "xtask-m15")?;

    // ① 열기 + 스키마 (받아 둔 것이 최신이면 갱신 생략)
    wait_state(
        &mut mcp,
        "게임 스키마",
        Duration::from_secs(180),
        |s| {
            s["log"].as_array().is_some_and(|l| {
                l.iter().any(|x| {
                    x.as_str().is_some_and(|x| {
                        x.starts_with("게임 스키마 갱신:") || x.starts_with("게임 스키마 최신")
                    })
                })
            }) && s["entities"].as_array().is_some_and(|e| e.len() == 14)
        },
    )?;
    let (sprite, state) = component(&mut mcp, "slime_a", "Sprite")?;
    let overridden = state["prefab"]["overridden"].to_string();
    if !sprite.contains("slime.png")
        || state["prefab"]["source"] != "prefabs/slime.prefab.ron"
        || !overridden.contains("Chaser")
        || overridden.contains("Sprite")
    {
        bail!("slime_a가 프리팹 인스턴스로 보이지 않음: {state}");
    }

    // ② 프리팹 놓기
    let placed = mcp.tool(
        "editor_place",
        &json!({ "asset": "prefabs/slime.prefab.ron", "x": 60.0, "y": -30.0 }),
    )?;
    let new_key = placed["selected"]
        .as_str()
        .context("놓은 인스턴스 키")?
        .to_owned();
    let (transform, _) = component(&mut mcp, &new_key, "Transform")?;
    let (chaser, _) = component(&mut mcp, &new_key, "Chaser")?;
    if !transform.contains("x: 60.0")
        || !transform.contains("z: 1.0")
        || speed(&chaser) != Some(16.0)
    {
        bail!("놓은 프리팹: 위치 x·y만 덮어써야 함 — Transform {transform}, Chaser {chaser}");
    }

    // ③ 덮어쓰기 → 되돌리기
    mcp.tool(
        "editor_set",
        &json!({ "key": "slime_b", "component": "Chaser", "value": "(speed: 99.0)" }),
    )?;
    let (chaser_set, _) = component(&mut mcp, "slime_b", "Chaser")?;
    mcp.tool(
        "editor_revert",
        &json!({ "key": "slime_b", "component": "Chaser" }),
    )?;
    let (chaser_reverted, state) = component(&mut mcp, "slime_b", "Chaser")?;
    if speed(&chaser_set) != Some(99.0)
        || speed(&chaser_reverted) != Some(16.0)
        || state["prefab"]["overridden"].to_string().contains("Chaser")
    {
        bail!("덮어쓰기·되돌리기: {chaser_set} → {chaser_reverted}, {state}");
    }

    // ④ 프리팹으로 만들기 → 안쪽 엔티티는 지울 수 없음
    let made = mcp.tool(
        "editor_prefab_create",
        &json!({ "key": "player", "path": "prefabs/ship.prefab.ron" }),
    )?;
    if !assets.join("prefabs/ship.prefab.ron").is_file()
        || !assets.join("prefabs/ship.prefab.ron.meta").is_file()
    {
        bail!("프리팹 파일·.meta가 생기지 않음: {made}");
    }
    let refused = mcp.tool("editor_delete", &json!({ "key": "player/flame" }))?;
    let (_, flame) = component(&mut mcp, "player/flame", "Sprite")?;
    if !refused["messages"].to_string().contains("프리팹 안 엔티티")
        || flame["prefab"]["local"] != "flame"
    {
        bail!("프리팹 안 엔티티 지우기가 거부되지 않음: {refused}");
    }

    // ⑤ 저장 → 안 바꾼 줄 그대로 → rengine asset check
    let original = std::fs::read_to_string(root.join("assets/scenes/dodge.scene.ron"))?;
    mcp.tool("editor_save", &json!({}))?;
    let scene_file = assets.join("scenes/dodge.scene.ron");
    let saved = std::fs::read_to_string(&scene_file)?;
    let slime_a_block: Vec<&str> = original
        .lines()
        .skip_while(|l| !l.contains("\"slime_a\": ("))
        .take(10)
        .collect();
    if !slime_a_block.iter().all(|l| saved.contains(l))
        || !saved.contains("prefabs/ship.prefab.ron")
        || saved.contains("\"player/flame\": (")
    {
        bail!("저장 결과가 기대와 다름:\n{saved}");
    }
    let schema = root.join(".engine/editor/dodge.schema.json");
    let check = Command::new(exe(root, "rengine"))
        .args(["asset", "check", path_str(&scene_file)?])
        .arg(path_str(&assets.join("prefabs"))?)
        .args(["--assets", path_str(&assets)?])
        .args(["--schema", path_str(&schema)?])
        .current_dir(root)
        .output()?;
    if !check.status.success() {
        bail!(
            "rengine asset check 실패:\n{}",
            String::from_utf8_lossy(&check.stdout)
        );
    }

    // ⑥ 프리팹 수정 → 다시 열기 → 덮어쓰지 않은 인스턴스만 바뀜
    let prefab_file = assets.join("prefabs/slime.prefab.ron");
    let prefab = std::fs::read_to_string(&prefab_file)?;
    std::fs::write(
        &prefab_file,
        prefab.replace("\"Chaser\": (speed: 16.0)", "\"Chaser\": (speed: 40.0)"),
    )?;
    mcp.tool("editor_open", &json!({ "path": "scenes/dodge.scene.ron" }))?;
    let speeds: Vec<Option<f64>> = ["slime_a", "slime_b", new_key.as_str()]
        .iter()
        .map(|k| component(&mut mcp, k, "Chaser").map(|(r, _)| speed(&r)))
        .collect::<Result<_>>()?;
    if speeds != [Some(18.0), Some(40.0), Some(40.0)] {
        bail!("프리팹 수정 반영: slime_a·slime_b·{new_key} 속도 {speeds:?} (기대 18, 40, 40)");
    }

    // ⑦ Play: 게임도 같은 에셋 사본의 프리팹으로
    mcp.tool("editor_play", &json!({}))?;
    wait_state(&mut mcp, "Play 실행", Duration::from_secs(180), |s| {
        s["play"] == "Running"
    })?;
    let game_info = root.join(".engine/editor/play-remote.json");
    wait_for(&game_info, Duration::from_secs(30))?;
    let mut game = connect(root, &game_info, "xtask-m15-game")?;
    let slime_b = game.tool("entity_get", &json!({ "entity": "slime_b" }))?;
    let flame = game.tool("entity_get", &json!({ "entity": "player/flame" }))?;
    let game_speed = slime_b["components"]["Chaser"]["speed"].as_f64();
    if game_speed != Some(40.0) || flame["components"]["Sprite"].is_null() {
        bail!("Play한 게임의 프리팹 펼치기: slime_b {slime_b}, flame {flame}");
    }
    drop(game);
    let stopped = mcp.tool("editor_stop", &json!({}))?;
    if stopped["play"] != "Stopped" {
        bail!("Stop 실패: {stopped}");
    }

    mcp.tool("engine_exit", &json!({}))?;
    let status = editor.0.wait()?;
    if !status.success() {
        bail!("에디터 종료 상태 {status}");
    }
    println!(
        "    M15 프리팹 (AI): slime_a = 인스턴스 (덮어쓰기 Chaser·Name·Transform) → 놓기 {new_key}: x·y만 덮어씀 (z 1.0 유지) → slime_b 속도 99 → 되돌리기 16 → player를 ship.prefab.ron으로 (flame 지우기 거부) → 저장: 안 바꾼 줄 그대로, asset check 통과 → 프리팹 속도 40: 인스턴스 {speeds:?} → Play: 게임 slime_b 속도 40, player/flame 있음"
    );
    Ok(())
}
