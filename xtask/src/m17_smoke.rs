//! M17 AI 쪽 확인: 에디터의 "프리팹에 적용"이 실행 중인 게임에 바로 반영된다 (프리팹 핫 리로드).
//!
//! ```text
//! dodge --headless --remote 0 --assets <사본>          ◄── engine_mcp (game) ◄── 이 테스트 (= AI 에이전트)
//! rengine-editor --headless --offscreen --remote 0 ..   ◄── engine_mcp (editor)
//!   ① 게임: 멈춤, 슬라임 Sprite 크기 16(프리팹), 속도 A 18·B 14(씬에서 덮어씀), 실행 중에 Slime B Sprite.flip_x = true
//!   ② 에디터: slime_b Sprite 크기 24 (덮어쓰기) → editor_prefab_apply → 덮어쓰기 사라짐, 프리팹 파일 24,
//!      같은 프리팹의 새 인스턴스도 24 (에디터 문서 안)
//!   ③ 게임: 파일 감시 → 핫 리로드 → 두 슬라임 크기 24, Slime B는 ID 그대로·flip_x 유지 (같은 컴포넌트 안 필드 단위),
//!      덮어쓴 속도 18·14 유지
//!   ④ prefab_reload: 이미 맞춰져 바뀐 것 없음, rengine asset check 통과
//! ```

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde_json::{Value as Json, json};

use crate::m15_smoke::{connect, copy_dir, wait_state};
use crate::mcp_smoke::{KillOnDrop, Mcp, exe, wait_for};
use crate::path_str;

/// (Chaser 속도, Sprite 크기 x, 엔티티 전체)
fn slime(mcp: &mut Mcp, name: &str) -> Result<(Option<f64>, Option<f64>, Json)> {
    let got = mcp.tool("entity_get", &json!({ "entity": name }))?;
    Ok((
        got["components"]["Chaser"]["speed"].as_f64(),
        got["components"]["Sprite"]["size"]["x"].as_f64(),
        got,
    ))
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
    let out = out.join("m17");
    let _ = std::fs::remove_dir_all(&out);
    let assets = out.join("assets");
    copy_dir(&root.join("assets"), &assets)?;
    let spawn = |exe_name: &str, info: &Path, extra: &[&str], logs: &str| -> Result<KillOnDrop> {
        let child = Command::new(exe(root, exe_name))
            .args(extra)
            .args(["--assets", path_str(&assets)?])
            .args(["--remote", "0", "--remote-info", path_str(info)?])
            .args(["--log-dir", path_str(&out.join(logs))?])
            .args(["--journal-dir", path_str(&out.join(logs))?])
            .current_dir(root)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| format!("{exe_name} 실행 실패"))?;
        Ok(KillOnDrop(child))
    };
    let game_info = out.join("game.json");
    let editor_info = out.join("editor.json");
    let mut game_proc = spawn("dodge", &game_info, &["--headless"], "game-logs")?;
    let mut editor_proc = spawn(
        "rengine-editor",
        &editor_info,
        &[
            "--headless",
            "--offscreen",
            "--size",
            "1280x720",
            "--game",
            "dodge",
            "--scene",
            "scenes/dodge.scene.ron",
        ],
        "editor-logs",
    )?;
    wait_for(&game_info, Duration::from_secs(30))?;
    wait_for(&editor_info, Duration::from_secs(30))?;
    let mut game = connect(root, &game_info, "xtask-m17-game")?;
    let mut editor = connect(root, &editor_info, "xtask-m17-editor")?;

    // ① 게임 상태
    game.tool("time_pause", &json!({}))?;
    let (a_speed, a_size, _) = slime(&mut game, "Slime A")?;
    let (b_speed, b_size, b_entity) = slime(&mut game, "Slime B")?;
    if (a_speed, b_speed, a_size, b_size) != (Some(18.0), Some(14.0), Some(16.0), Some(16.0)) {
        bail!("시작 상태가 다름: A {a_speed:?}/{a_size:?}, B {b_speed:?}/{b_size:?}");
    }
    game.tool(
        "component_set",
        &json!({ "entity": "Slime B", "component": "Sprite", "path": "flip_x", "value": true }),
    )?;

    // ② 에디터: 덮어쓰기 → 프리팹에 적용
    wait_state(
        &mut editor,
        "dodge 열기·스키마",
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
    editor.tool(
        "editor_set",
        &json!({ "key": "slime_b", "component": "Sprite", "value": "(size: (x: 24.0, y: 24.0))" }),
    )?;
    let state = editor.tool("editor_state", &json!({ "entity": "slime_b" }))?;
    if !state["prefab"]["overridden"].to_string().contains("Sprite") {
        bail!("slime_b Sprite가 덮어쓰기가 아님: {}", state["prefab"]);
    }
    editor.tool(
        "editor_prefab_apply",
        &json!({ "key": "slime_b", "component": "Sprite" }),
    )?;
    let state = editor.tool("editor_state", &json!({ "entity": "slime_b" }))?;
    let prefab_file = assets.join("prefabs/slime.prefab.ron");
    let text = std::fs::read_to_string(&prefab_file)?;
    if state["prefab"]["overridden"].to_string().contains("Sprite")
        || !text.contains("size: (x: 24.0, y: 24.0)")
        || !text.starts_with("// 슬라임 프리팹")
    {
        bail!(
            "적용 결과가 다름: overridden {}, 파일:
{text}
로그 {}",
            state["prefab"]["overridden"],
            state["log"]
        );
    }
    editor.tool(
        "editor_place",
        &json!({ "asset": "prefabs/slime.prefab.ron", "x": 40, "y": 40 }),
    )?;
    let placed = editor.tool("editor_state", &json!({}))?;
    let new_key = placed["selected"].as_str().unwrap_or_default().to_owned();
    let new_state = editor.tool("editor_state", &json!({ "entity": new_key }))?;
    if !new_state["components"]["Sprite"]
        .as_str()
        .is_some_and(|c| c.contains("24.0"))
    {
        bail!("새 인스턴스 {new_key}가 적용한 값을 따르지 않음: {new_state}");
    }

    // ③ 게임: 파일 감시 → 핫 리로드
    let started = Instant::now();
    let b_after = loop {
        let (_, size, got) = slime(&mut game, "Slime B")?;
        if size == Some(24.0) {
            break got;
        }
        if started.elapsed() > Duration::from_secs(15) {
            bail!("게임에 프리팹 변경이 반영되지 않음: {got}");
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    let reload_secs = started.elapsed().as_secs_f64();
    let (a_speed2, a_size2, _) = slime(&mut game, "Slime A")?;
    let flip = b_after["components"]["Sprite"]["flip_x"].clone();
    let b_speed2 = b_after["components"]["Chaser"]["speed"].as_f64();
    if a_size2 != Some(24.0)
        || (a_speed2, b_speed2) != (Some(18.0), Some(14.0))
        || b_after["id"] != b_entity["id"]
        || flip != true
    {
        bail!(
            "핫 리로드 결과가 다름: A 크기 {a_size2:?} 속도 {a_speed2:?}, B 속도 {b_speed2:?}, id {} → {}, flip_x {flip}",
            b_entity["id"],
            b_after["id"]
        );
    }

    // ④ 다시 맞춰도 바뀐 것 없음, 검사 통과
    let again = game.tool("prefab_reload", &json!({}))?;
    if again["changed"] != json!([]) || again["errors"] != json!([]) {
        bail!("이미 맞춘 뒤 prefab_reload가 또 바꿈: {again}");
    }
    let schema = root.join(".engine/editor/dodge.schema.json");
    let check = Command::new(exe(root, "rengine"))
        .args(["asset", "check", path_str(&assets.join("prefabs"))?])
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

    game.tool("engine_exit", &json!({}))?;
    editor.tool("engine_exit", &json!({}))?;
    let _ = game_proc.0.wait();
    let _ = editor_proc.0.wait();
    println!(
        "    M17 프리팹 적용·핫 리로드 (AI): 에디터 slime_b Sprite 크기 24 덮어쓰기 → editor_prefab_apply (덮어쓰기 사라짐, 파일 24·주석 유지, 새 인스턴스 {new_key}도 24) → 실행 중 게임 {reload_secs:.1}초 안에 두 슬라임 크기 16 → 24 (Slime B ID 그대로, 실행 중 flip_x 유지, 덮어쓴 속도 18·14 유지) → prefab_reload 인스턴스 {}개 변경 없음, asset check 통과",
        again["instances"]
    );
    Ok(())
}
