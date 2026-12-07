//! M52 AI 스모크: 3D 검증 게임 shrine을 묶음으로 패키징해 돌리고, 타이틀에서 시작해 AI 봇이 내비메시 길로 불씨 셋을 모으고 골렘을 베며 사당까지 플레이한다.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use crate::m15_smoke::connect;
use crate::mcp_smoke::{KillOnDrop, Mcp, exe, wait_for};
use crate::path_str;

/// 봇 결과.
struct Run {
    ticks: u32,
    swings: u32,
    felled: usize,
    hero: Value,
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or(f64::NAN)
}

fn position(mcp: &mut Mcp, name: &str) -> Option<[f64; 3]> {
    let e = mcp.tool("entity_get", &json!({ "entity": name })).ok()?;
    let t = &e["components"]["Transform"]["translation"];
    Some([num(&t["x"]), num(&t["y"]), num(&t["z"])])
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &[
            "build",
            "--quiet",
            "-p",
            "shrine",
            "-p",
            "engine_cli",
            "-p",
            "engine_mcp",
        ],
    )?;
    let out = out.join("m52");
    let _ = std::fs::remove_dir_all(&out);
    let dist = out.join("dist");
    let package = Command::new(exe(root, "rengine"))
        .args([
            "package", "shrine", "--debug", "--no-zip", "--pak", "--frames", "60",
        ])
        .args(["--out", path_str(&dist)?])
        .current_dir(root)
        .output()
        .context("rengine package 실행 실패")?;
    if !package.status.success() {
        bail!(
            "shrine 패키지 실패: {}",
            String::from_utf8_lossy(&package.stdout)
        );
    }
    let info = out.join("remote.json");
    let game = Command::new(exe(root, "shrine"))
        .args(["--headless", "--offscreen", "--size", "960x540", "--title"])
        .args(["--remote", "0", "--remote-info", path_str(&info)?])
        .args(["--log-dir", path_str(&out.join("saved/logs"))?])
        .args(["--journal-dir", path_str(&out.join("journal"))?])
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("shrine 실행 실패")?;
    let mut game = KillOnDrop(game);
    wait_for(&info, Duration::from_secs(60))?;
    let mut mcp = connect(root, &info, "xtask-m52")?;
    mcp.tool("time_pause", &json!({}))?;
    mcp.tool("time_step", &json!({ "frames": 3 }))?;
    mcp.tool("ui_click", &json!({ "node": "title/start" }))?;
    mcp.tool("time_step", &json!({ "frames": 90 }))?;
    let scene = mcp.tool("scene_status", &json!({}))?;
    let shot = out.join("play.png");
    let run = play(&mut mcp)?;
    mcp.tool("render_screenshot", &json!({ "path": path_str(&shot)? }))?;
    mcp.tool("time_step", &json!({ "frames": 5 }))?;
    let tree = mcp.tool("ui_tree", &json!({}))?.to_string();
    let state = mcp.tool("state_get", &json!({}))?["current"].clone();
    mcp.tool("engine_exit", &json!({}))?;
    let _ = game.0.wait();
    let save = std::fs::read_to_string(out.join("saved/saves/shrine.save.ron")).unwrap_or_default();
    let hp = run.hero["hp"].as_u64().unwrap_or(0);
    if state != json!("clear")
        || scene["current"] != json!("scenes/shrine_1.scene.ron")
        || run.hero["embers"] != json!(3)
        || hp == 0
        || !tree.contains("clear/again")
        || !save.contains("best_time")
        || !shot.exists()
    {
        bail!(
            "shrine 플레이가 어긋남: 상태 {state}, 씬 {}, 주인공 {}, 저장 {}",
            scene["current"],
            run.hero,
            save.len()
        );
    }
    println!(
        "    M52 3D 검증 게임 (AI, shrine): 묶음 패키지 → 타이틀 ui_click 시작 → 골짜기 → 봇 {}틱(6프레임씩, nav3d_path 길 + 스틱 입력) 칼질 {}번·골렘 {}마리 쓰러뜨림 → 불씨 3/3 → 사당 도착 (체력 {hp}/5, {:.1}초) → 결과 창·최고 기록 저장",
        run.ticks,
        run.swings,
        run.felled,
        num(&run.hero["time"])
    );
    Ok(())
}

/// 봇: 가장 가까운 남은 불씨(다 모으면 사당)로 내비메시 길을 따라 달리고, 골렘이 칼 거리 안이면 돌아서 벤다.
fn play(mcp: &mut Mcp) -> Result<Run> {
    let camera = mcp.tool("camera3d_status", &json!({}))?;
    let yaw = num(&camera["yaw"]).to_radians();
    let forward = (-yaw.sin(), -yaw.cos());
    let right = (yaw.cos(), -yaw.sin());
    mcp.tool("input_key", &json!({ "key": "ShiftLeft", "mode": "Press" }))?;
    let mut swings = 0;
    let golems = ["Golem1", "Golem2", "Golem3", "Golem4"];
    for tick in 0..1500 {
        let Some(me) = position(mcp, "Player") else {
            bail!("주인공이 없음");
        };
        let mut goal = None;
        for name in ["Ember1", "Ember2", "Ember3"] {
            if let Some(p) = position(mcp, name) {
                let d = (p[0] - me[0]).hypot(p[2] - me[2]);
                if goal.is_none_or(|(bd, _)| d < bd) {
                    goal = Some((d, p));
                }
            }
        }
        let target = match goal {
            Some((_, p)) => p,
            None => position(mcp, "Shrine").unwrap_or([0.0, 2.4, 0.0]),
        };
        let mut threat = None;
        for name in golems {
            if let Some(p) = position(mcp, name) {
                let d = (p[0] - me[0]).hypot(p[2] - me[2]);
                if d < 2.0 && threat.is_none_or(|(bd, _)| d < bd) {
                    threat = Some((d, p));
                }
            }
        }
        let aim = if let Some((_, p)) = threat {
            p
        } else {
            let path = mcp.tool("nav3d_path", &json!({ "from": me, "to": target }))?;
            path["points"]
                .as_array()
                .and_then(|p| p.get(1))
                .map_or(target, |q| [num(&q[0]), num(&q[1]), num(&q[2])])
        };
        let (dx, dz) = (aim[0] - me[0], aim[2] - me[2]);
        let len = dx.hypot(dz).max(1e-6);
        let (dx, dz) = (dx / len, dz / len);
        let stick_y = dx * forward.0 + dz * forward.1;
        let stick_x = dx * right.0 + dz * right.1;
        let scale = if threat.is_some() { 0.3 } else { 1.0 };
        mcp.tool(
            "input_gamepad",
            &json!({ "axis": "LeftStickX", "value": stick_x * scale }),
        )?;
        mcp.tool(
            "input_gamepad",
            &json!({ "axis": "LeftStickY", "value": stick_y * scale }),
        )?;
        if threat.is_some() && tick % 3 == 0 {
            mcp.tool("input_key", &json!({ "key": "J" }))?;
            swings += 1;
        }
        mcp.tool("time_step", &json!({ "frames": 6 }))?;
        if mcp.tool("state_get", &json!({}))?["current"] == json!("clear") {
            let mut left = 0;
            for name in golems {
                left += usize::from(position(mcp, name).is_some());
            }
            let hero =
                mcp.tool("entity_get", &json!({ "entity": "Player" }))?["components"]["Hero"]
                    .clone();
            return Ok(Run {
                ticks: tick,
                swings,
                felled: golems.len() - left,
                hero,
            });
        }
    }
    let hero = mcp.tool("entity_get", &json!({ "entity": "Player" }))?;
    bail!(
        "봇이 1500틱 안에 사당에 닿지 못함: {}",
        hero["components"]["Hero"]
    )
}
