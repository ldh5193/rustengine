//! M45 AI 스모크: viewer3d의 스킨 캐릭터를 상태 머신 매개변수·트리거로 움직이고, 뼈 위치·화면 픽셀·뼈에 붙인 칼로 확인한다.

use std::path::Path;

use anyhow::{Result, bail};
use serde_json::{Value, json};

use crate::mcp_smoke::Mcp;
use crate::smoke_util::{changed, launch, shot};

fn status(mcp: &mut Mcp, bone: &str) -> Result<Value> {
    mcp.tool("anim3d_status", &json!({ "entity": "Hero", "bone": bone }))
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "viewer3d", "-p", "engine_mcp"],
    )?;
    let out = out.join("m45");
    let _ = std::fs::remove_dir_all(&out);
    let (mut game, mut mcp) = launch(
        root,
        &out,
        "viewer3d",
        "xtask-m45",
        &["--headless", "--offscreen", "--size", "960x540"],
    )?;
    mcp.tool("time_step", &json!({ "frames": 5 }))?;
    let idle = status(&mut mcp, "ShinL")?;
    let idle_shot = shot(&mut mcp, &out.join("idle.png"), 1)?;
    let set = |mcp: &mut Mcp, param: &str, value: Option<f64>| {
        mcp.tool(
            "anim3d_set",
            &json!({ "entity": "Hero", "param": param, "value": value }),
        )
    };
    set(&mut mcp, "speed", Some(3.0))?;
    mcp.tool("time_step", &json!({ "frames": 40 }))?;
    let run = status(&mut mcp, "ShinL")?;
    let run_shot = shot(&mut mcp, &out.join("run.png"), 1)?;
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
    let pixels = changed(&idle_shot, &run_shot, 24);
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
