//! M6 AI 스모크: 명령 저널 재생으로 이중 처치 버그를 같은 프레임에 재현한다.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value as Json, json};

use crate::mcp_smoke::{KillOnDrop, Mcp, exe, start_bridge, wait_for};
use crate::{cargo, path_str};

/// (프레임, 적, 점수).
type Kill = (u64, String, u64);

fn kills(logs: &Path) -> Result<Vec<Kill>> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(logs)? {
        let text = std::fs::read_to_string(entry?.path())?;
        for line in text.lines() {
            let value: Json = serde_json::from_str(line)?;
            if value["message"] == "적 처치" {
                out.push((
                    value["frame"].as_u64().unwrap_or(0),
                    value["fields"]["enemy"].as_str().unwrap_or("").to_owned(),
                    value["fields"]["score"].as_u64().unwrap_or(0),
                ));
            }
        }
    }
    Ok(out)
}

fn doubles(kills: &[Kill]) -> Vec<(String, Vec<u64>)> {
    let mut by_enemy: BTreeMap<&str, Vec<u64>> = BTreeMap::new();
    for (frame, enemy, _) in kills {
        by_enemy.entry(enemy).or_default().push(*frame);
    }
    by_enemy
        .into_iter()
        .filter(|(_, frames)| frames.len() > 1)
        .map(|(e, f)| (e.to_owned(), f))
        .collect()
}

fn swarm(root: &Path) -> Command {
    let mut cmd = Command::new(exe(root, "swarm"));
    cmd.args(["--headless", "--seed", "7"])
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    cargo(root, &["build", "--quiet", "-p", "swarm"])?;
    let out = out.join("m6");
    if out.exists() {
        std::fs::remove_dir_all(&out).context("이전 M6 결과 삭제 실패")?;
    }
    let journal_dir = out.join("journal-live");
    let live_logs = out.join("logs-live");
    let info = out.join("remote.json");

    let game = swarm(root)
        .args(["--remote", "0", "--remote-info", path_str(&info)?])
        .args(["--log-dir", path_str(&live_logs)?])
        .args(["--journal-dir", path_str(&journal_dir)?])
        .spawn()
        .context("swarm 실행 실패")?;
    let mut game = KillOnDrop(game);
    wait_for(&info, Duration::from_secs(30))?;
    let mut mcp = start_bridge(root, &info)?;
    mcp.request(
        "initialize",
        &json!({ "protocolVersion": "2025-06-18", "capabilities": {},
                 "clientInfo": { "name": "xtask-m6", "version": "0" } }),
    )?;
    mcp.notify("notifications/initialized")?;
    mcp.request("tools/list", &json!({}))?;
    play(&mut mcp)?;
    let state = mcp.tool(
        "script_eval",
        &json!({ "code": "local p = world.find('Player').Player return { score = p.score, kills = p.kills, hp = p.hp }" }),
    )?["result"]
        .clone();
    mcp.tool("engine_exit", &json!({}))?;
    let _ = game.0.wait()?;
    let live = kills(&live_logs)?;
    let found = doubles(&live);
    let Some((enemy, frames)) = found.first() else {
        bail!(
            "플레이 중 이중 처치가 일어나지 않음 (처치 {}회): {state}",
            live.len()
        );
    };

    let journal = std::fs::read_dir(&journal_dir)?
        .next()
        .context("저널이 없음")??
        .path();
    let text = std::fs::read_to_string(&journal)?;
    let last = text
        .lines()
        .filter_map(|l| serde_json::from_str::<Json>(l).ok())
        .filter_map(|v| v["frame"].as_u64())
        .max()
        .unwrap_or(0);
    let replay_logs = out.join("logs-replay");
    let status = swarm(root)
        .args(["--replay", path_str(&journal)?])
        .args(["--frames", &(last + 1).to_string()])
        .args(["--log-dir", path_str(&replay_logs)?])
        .args(["--journal-dir", path_str(&out.join("journal-replay"))?])
        .status()
        .context("재생 실행 실패")?;
    let replayed = kills(&replay_logs)?;
    let live_until: Vec<&Kill> = live.iter().filter(|k| k.0 <= last + 1).collect();
    let replayed_ref: Vec<&Kill> = replayed.iter().collect();
    if !status.success() || live_until != replayed_ref {
        bail!(
            "재생 결과가 다름 ({status}): 실시간 처치 {}회 / 재생 {}회",
            live_until.len(),
            replayed.len()
        );
    }
    println!(
        "    M6 버그 재현: AI 플레이(명령 {}줄) → 적 {enemy}이(가) 프레임 {frames:?}에 이중 처치 (이중 처치 적 {}마리, 상태 {state}) → 저널 재생에서 처치 {}회가 프레임·적·점수까지 같음",
        text.lines().count() - 1,
        found.len(),
        replayed.len()
    );
    Ok(())
}

/// 플레이를 시작하는 프레임. 멈추기 전 실시간으로 지난 프레임 수와 무관하게 같은 상태에서 시작한다.
const START_FRAME: u64 = 120;

fn play(mcp: &mut Mcp) -> Result<()> {
    let paused = mcp.tool("time_pause", &json!({}))?["frame"]
        .as_u64()
        .context("time_pause 결과에 frame 없음")?;
    if paused >= START_FRAME {
        bail!(
            "멈춘 프레임 {paused}이(가) 시작 프레임 {START_FRAME}을 지남 (게임이 너무 늦게 붙음)"
        );
    }
    mcp.tool("time_step", &json!({ "frames": START_FRAME - paused }))?;
    let aims = ["ArrowRight", "ArrowUp", "ArrowLeft", "ArrowDown"];
    let moves = ["W", "S"];
    for round in 0..12 {
        let aim = aims[round % aims.len()];
        let step = moves[round % moves.len()];
        mcp.tool("input_key", &json!({ "key": aim, "mode": "Press" }))?;
        mcp.tool("input_key", &json!({ "key": step, "mode": "Press" }))?;
        mcp.tool("time_step", &json!({ "frames": 30 }))?;
        mcp.tool("input_key", &json!({ "key": step, "mode": "Release" }))?;
        mcp.tool("time_step", &json!({ "frames": 60 }))?;
        mcp.tool("input_key", &json!({ "key": aim, "mode": "Release" }))?;
    }
    Ok(())
}
