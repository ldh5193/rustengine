//! M45 AI 스모크: viewer3d의 스킨 캐릭터를 상태 머신 매개변수·트리거로 움직이고, 뼈 위치·화면 픽셀·뼈에 붙인 칼로 확인한다.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use crate::m15_smoke::connect;
use crate::mcp_smoke::{KillOnDrop, Mcp, exe, wait_for};
use crate::path_str;

fn shot(mcp: &mut Mcp, path: &Path) -> Result<(u32, Vec<u8>)> {
    let _ = std::fs::remove_file(path);
    mcp.tool("render_screenshot", &json!({ "path": path_str(path)? }))?;
    mcp.tool("time_step", &json!({ "frames": 1 }))?;
    wait_for(path, Duration::from_secs(10))?;
    crate::m19_smoke::rgba(path)
}

fn status(mcp: &mut Mcp, bone: &str) -> Result<Value> {
    mcp.tool("anim3d_status", &json!({ "entity": "Hero", "bone": bone }))
}

fn changed(a: &(u32, Vec<u8>), b: &(u32, Vec<u8>)) -> usize {
    a.1.chunks(4)
        .zip(b.1.chunks(4))
        .filter(|(p, q)| p.iter().zip(q.iter()).any(|(x, y)| x.abs_diff(*y) > 24))
        .count()
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "viewer3d", "-p", "engine_mcp"],
    )?;
    let out = out.join("m45");
    let _ = std::fs::remove_dir_all(&out);
    let info = out.join("remote.json");
    let game = Command::new(exe(root, "viewer3d"))
        .args(["--headless", "--offscreen", "--size", "960x540"])
        .args(["--remote", "0", "--remote-info", path_str(&info)?])
        .args(["--log-dir", path_str(&out.join("logs"))?])
        .args(["--journal-dir", path_str(&out.join("journal"))?])
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("viewer3d 실행 실패")?;
    let mut game = KillOnDrop(game);
    wait_for(&info, Duration::from_secs(30))?;
    let mut mcp = connect(root, &info, "xtask-m45")?;
    mcp.tool("time_pause", &json!({}))?;
    mcp.tool("time_step", &json!({ "frames": 5 }))?;
    let idle = status(&mut mcp, "ShinL")?;
    let idle_shot = shot(&mut mcp, &out.join("idle.png"))?;
    let set = |mcp: &mut Mcp, param: &str, value: Option<f64>| {
        mcp.tool(
            "anim3d_set",
            &json!({ "entity": "Hero", "param": param, "value": value }),
        )
    };
    set(&mut mcp, "speed", Some(3.0))?;
    mcp.tool("time_step", &json!({ "frames": 40 }))?;
    let run = status(&mut mcp, "ShinL")?;
    let run_shot = shot(&mut mcp, &out.join("run.png"))?;
    let hand_before = status(&mut mcp, "ArmR")?["bone"].clone();
    set(&mut mcp, "speed", Some(0.0))?;
    set(&mut mcp, "wave", None)?;
    mcp.tool("time_step", &json!({ "frames": 30 }))?;
    let wave = status(&mut mcp, "ArmR")?;
    let sword = mcp.tool("entity_get", &json!({ "entity": "Sword" }))?;
    mcp.tool("time_step", &json!({ "frames": 60 }))?;
    let back = status(&mut mcp, "ArmR")?;
    mcp.tool("engine_exit", &json!({}))?;
    let _ = game.0.wait();
    let y = |v: &Value| v["bone"][1].as_f64().unwrap_or_default();
    let pixels = changed(&idle_shot, &run_shot);
    let lift = (y(&run) - y(&idle)).abs();
    if idle["state"] != json!("idle")
        || run["state"] != json!("run")
        || run["clip"] != json!("Run")
        || wave["state"] != json!("wave")
        || back["state"] != json!("idle")
        || lift < 0.02
        || pixels < 300
        || sword["parent"]["name"] != json!("ArmR")
        || wave["bone"] == hand_before
    {
        bail!(
            "3D 애니메이션이 어긋남: idle {idle}\n run {run}\n wave {wave}\n back {back}\n 바뀐 픽셀 {pixels}, 칼 {}",
            sword["parent"]
        );
    }
    println!(
        "    M45 스켈레탈 애니메이션 (AI, viewer3d): speed 3 → idle→walk→run (클립 Run), 왼쪽 정강이 높이 {:.3} → {:.3} m, 바뀐 픽셀 {pixels} → 트리거 wave → wave → 한 바퀴 뒤 idle, 칼은 ArmR 뼈의 자식",
        y(&idle),
        y(&run)
    );
    Ok(())
}
