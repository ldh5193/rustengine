//! M44 AI 스모크: 2D 검증 게임 lantern을 묶음으로 패키징해 돌리고, 타이틀에서 시작 버튼을 눌러 AI 봇이 깃발까지 플레이한다.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use crate::m15_smoke::connect;
use crate::mcp_smoke::{KillOnDrop, Mcp, exe, wait_for};
use crate::path_str;

/// 봇 결과: (틱, 점프 수, 동전, 목숨, 시간).
type Run = (u32, u32, u64, u64, f64);

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &[
            "build",
            "--quiet",
            "-p",
            "lantern",
            "-p",
            "engine_cli",
            "-p",
            "engine_mcp",
        ],
    )?;
    let out = out.join("m44");
    let _ = std::fs::remove_dir_all(&out);
    let dist = out.join("dist");
    let package = Command::new(exe(root, "rengine"))
        .args([
            "package", "lantern", "--debug", "--no-zip", "--pak", "--frames", "60",
        ])
        .args(["--out", path_str(&dist)?])
        .current_dir(root)
        .output()
        .context("rengine package 실행 실패")?;
    if !package.status.success() {
        bail!(
            "lantern 패키지 실패: {}",
            String::from_utf8_lossy(&package.stdout)
        );
    }

    let info = out.join("remote.json");
    let game = Command::new(exe(root, "lantern"))
        .args(["--headless", "--offscreen", "--size", "960x540", "--title"])
        .args(["--remote", "0", "--remote-info", path_str(&info)?])
        .args(["--log-dir", path_str(&out.join("saved/logs"))?])
        .args(["--journal-dir", path_str(&out.join("journal"))?])
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("lantern 실행 실패")?;
    let mut game = KillOnDrop(game);
    wait_for(&info, Duration::from_secs(30))?;
    let mut mcp = connect(root, &info, "xtask-m44")?;
    mcp.tool("time_pause", &json!({}))?;
    mcp.tool("time_step", &json!({ "frames": 3 }))?;
    mcp.tool("ui_click", &json!({ "node": "title/start" }))?;
    mcp.tool("time_step", &json!({ "frames": 60 }))?;
    let scene = mcp.tool("scene_status", &json!({}))?;
    let (ticks, jumps, coins, hearts, time) = play(&mut mcp)?;
    mcp.tool("time_step", &json!({ "frames": 5 }))?;
    let tree = mcp.tool("ui_tree", &json!({}))?.to_string();
    let state = mcp.tool("state_get", &json!({}))?["current"].clone();
    mcp.tool("engine_exit", &json!({}))?;
    let _ = game.0.wait();
    let save =
        std::fs::read_to_string(out.join("saved/saves/lantern.save.ron")).unwrap_or_default();
    if state != json!("clear")
        || scene["current"] != json!("scenes/lantern_1.scene.ron")
        || coins < 5
        || hearts == 0
        || !tree.contains("clear/again")
        || !save.contains("best_coins")
    {
        bail!(
            "lantern 플레이가 어긋남: 상태 {state}, 씬 {}, 동전 {coins}, 목숨 {hearts}, 저장 {}",
            scene["current"],
            save.len()
        );
    }
    println!(
        "    M44 2D 검증 게임 (AI, lantern): 묶음 패키지 → 타이틀 ui_click 시작 → 페이드 뒤 1단계 → 봇 {ticks}틱(3프레임씩) 점프 {jumps}번 → 깃발 도착 (동전 {coins}/16, 목숨 {hearts}, {time:.1}초) → 결과 창·최고 기록 저장"
    );
    Ok(())
}

/// 봇: 오른쪽을 누른 채, 땅에서 앞이 구덩이·벽·슬라임·가시면 점프한다.
fn play(mcp: &mut Mcp) -> Result<Run> {
    mcp.tool("input_key", &json!({ "key": "D", "mode": "Press" }))?;
    let (mut held, mut jumps) = (0, 0);
    for tick in 0..400 {
        let c = mcp.tool("physics_character", &json!({ "entity": "Player" }))?;
        let (x, y) = (num(&c["position"][0]), num(&c["position"][1]));
        if held > 0 {
            held -= 1;
            if held == 0 {
                mcp.tool("input_key", &json!({ "key": "Space", "mode": "Release" }))?;
            }
        } else if c["grounded"] == json!(true) && ahead_is_trouble(mcp, x, y)? {
            mcp.tool("input_key", &json!({ "key": "Space", "mode": "Press" }))?;
            held = 8;
            jumps += 1;
        }
        mcp.tool("time_step", &json!({ "frames": 3 }))?;
        if mcp.tool("state_get", &json!({}))?["current"] == json!("clear") {
            let p = mcp.tool("entity_get", &json!({ "entity": "Player" }))?["components"]
                ["LanternPlayer"]
                .clone();
            let count = |v: &Value| v.as_u64().unwrap_or_default();
            return Ok((
                tick,
                jumps,
                count(&p["coins"]),
                count(&p["hearts"]),
                num(&p["time"]),
            ));
        }
    }
    bail!("봇이 400틱 안에 깃발에 닿지 못함")
}

fn ahead_is_trouble(mcp: &mut Mcp, x: f64, y: f64) -> Result<bool> {
    let ray = |dx: f64, dy: f64, ox: f64, oy: f64, max: f64| json!({ "x": x + ox, "y": y + oy, "dx": dx, "dy": dy, "max": max, "sensors": false, "exclude": "Player" });
    let floor = mcp.tool("physics_raycast", &ray(0.0, -1.0, 22.0, 0.0, 40.0))?;
    let wall = mcp.tool("physics_raycast", &ray(1.0, 0.0, 0.0, -4.0, 22.0))?;
    let mut danger = false;
    for name in ["Slime", "Spikes"] {
        let e = mcp.tool("entity_get", &json!({ "entity": name }))?;
        let dx = num(&e["components"]["Transform"]["translation"]["x"]) - x;
        danger |= dx > 0.0 && dx < 44.0;
    }
    Ok(floor["hit"].is_null() || !wall["hit"].is_null() || danger)
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or_default()
}
