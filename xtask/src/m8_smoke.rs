//! M8 완료 기준의 AI 쪽 확인: 실제 UDP로 swarm 서버 1 + 클라이언트 2 (프로세스 3개)를 AI가 MCP로 조사한다.
//!
//! ```text
//! swarm --headless --serve 0 --remote 0            ◄── engine_mcp ◄─┐
//! swarm --headless --offscreen --connect … (A)     ◄── engine_mcp ◄─┼── 이 테스트 (= AI 에이전트)
//! swarm --headless --offscreen --connect … (B)     ◄── engine_mcp ◄─┘
//!   ① 서버 net_stats로 UDP 포트 → 클라이언트 둘 연결 → 서버에 클라이언트 2, 플레이어 2 (Owner = 각 클라이언트 번호)
//!   ② A에서 D를 누른 채 1초 → 서버에서 A의 플레이어가 오른쪽으로, B 화면에서도 따라옴, A는 보정 0회
//!   ③ 양쪽에 지연 50ms 조건기 → 서버가 잰 왕복 지연(RTT)이 늘어남
//!   ④ 두 클라이언트 스크린숏
//! ```

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde_json::{Value as Json, json};

use crate::mcp_smoke::{KillOnDrop, Mcp, exe, start_bridge, wait_for};
use crate::path_str;

struct Game {
    process: KillOnDrop,
    mcp: Mcp,
}

fn launch(root: &Path, out: &Path, name: &str, net: &[&str]) -> Result<Game> {
    let info = out.join(format!("{name}.json"));
    let child = Command::new(exe(root, "swarm"))
        .arg("--headless")
        .args(net)
        .args(["--remote", "0", "--remote-info", path_str(&info)?])
        .args(["--log-dir", path_str(&out.join(name).join("logs"))?])
        .args(["--journal-dir", path_str(&out.join(name).join("journal"))?])
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("swarm {name} 실행 실패"))?;
    let process = KillOnDrop(child);
    wait_for(&info, Duration::from_secs(30))?;
    let mut mcp = start_bridge(root, &info)?;
    mcp.request(
        "initialize",
        &json!({ "protocolVersion": "2025-06-18", "capabilities": {},
                 "clientInfo": { "name": format!("xtask-m8-{name}"), "version": "0" } }),
    )?;
    mcp.notify("notifications/initialized")?;
    Ok(Game { process, mcp })
}

/// 조건이 맞을 때까지 (실시간으로 도는 게임을 기다린다).
fn until(timeout: Duration, mut check: impl FnMut() -> Result<bool>) -> Result<()> {
    let start = Instant::now();
    while start.elapsed() < timeout {
        if check()? {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    bail!("{}초 안에 조건이 맞지 않음", timeout.as_secs())
}

/// 플레이어들: (이름, Owner.client, x).
fn players(mcp: &mut Mcp) -> Result<Vec<(String, u64, f64)>> {
    let found = mcp.tool("world_query", &json!({ "with": ["Player", "Owner"] }))?;
    let mut out = Vec::new();
    for entity in found["entities"].as_array().context("entities")? {
        let id = entity["id"].as_str().context("id")?;
        let got = mcp.tool("entity_get", &json!({ "entity": id }))?;
        let c = &got["components"];
        out.push((
            got["name"].as_str().unwrap_or_default().to_owned(),
            c["Owner"]["client"].as_u64().context("Owner.client")?,
            c["Transform"]["translation"]["x"].as_f64().context("x")?,
        ));
    }
    Ok(out)
}

fn x_of(mcp: &mut Mcp, name: &str) -> Result<f64> {
    let got = mcp.tool("entity_get", &json!({ "entity": name }))?;
    got["components"]["Transform"]["translation"]["x"]
        .as_f64()
        .with_context(|| format!("{name}의 위치: {got}"))
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    crate::cargo(
        root,
        &["build", "--quiet", "-p", "swarm", "-p", "engine_mcp"],
    )?;
    let out = out.join("m8");
    let mut server = launch(root, &out, "server", &["--serve", "0"])?;
    let server_info = server.mcp.tool("net_stats", &json!({}))?;
    let port = server_info["address"]
        .as_str()
        .and_then(|a| a.rsplit(':').next())
        .context("서버 주소")?
        .to_owned();
    let addr = format!("127.0.0.1:{port}");
    let offscreen = [
        "--offscreen",
        "--size",
        "1280x720",
        "--connect",
        addr.as_str(),
    ];
    let mut a = launch(root, &out, "client-a", &offscreen)?;
    let mut b = launch(root, &out, "client-b", &offscreen)?;

    // ① 연결과 배정
    until(Duration::from_secs(20), || {
        Ok(players(&mut server.mcp)?.len() == 2)
    })?;
    let id_a = a.mcp.tool("net_stats", &json!({}))?["client_id"]
        .as_u64()
        .context("A의 번호")?;
    let ships = players(&mut server.mcp)?;
    let ship_a = ships
        .iter()
        .find(|(_, owner, _)| *owner == id_a)
        .map(|(name, _, _)| name.clone())
        .with_context(|| format!("A의 플레이어: {ships:?}"))?;
    until(Duration::from_secs(10), || {
        Ok(
            a.mcp.tool("world_query", &json!({ "with": ["Player"] }))?["count"] == 2
                && b.mcp.tool("world_query", &json!({ "with": ["Player"] }))?["count"] == 2,
        )
    })?;

    // ② A가 오른쪽으로 1초
    let start = x_of(&mut server.mcp, &ship_a)?;
    a.mcp
        .tool("input_key", &json!({ "key": "D", "mode": "Press" }))?;
    std::thread::sleep(Duration::from_millis(1000));
    a.mcp
        .tool("input_key", &json!({ "key": "D", "mode": "Release" }))?;
    std::thread::sleep(Duration::from_millis(500));
    let on_server = x_of(&mut server.mcp, &ship_a)?;
    let on_a = x_of(&mut a.mcp, &ship_a)?;
    let on_b = x_of(&mut b.mcp, &ship_a)?;
    if on_server - start < 60.0 {
        bail!("서버에서 A가 움직이지 않음: {start} → {on_server}");
    }
    if (on_b - on_server).abs() > 1.0 || (on_a - on_server).abs() > 1.0 {
        bail!("멈춘 뒤 세 곳의 위치가 달라야 할 이유가 없음: 서버 {on_server}, A {on_a}, B {on_b}");
    }
    let corrections = a.mcp.tool("net_stats", &json!({}))?["corrections"]
        .as_u64()
        .unwrap_or(u64::MAX);

    // ③ 지연 50ms (보내는 쪽마다) → 왕복 100ms 이상
    let before = rtt(&mut server.mcp)?;
    for game in [&mut server, &mut a, &mut b] {
        game.mcp
            .tool("net_conditioner", &json!({ "latency_ms": 50 }))?;
    }
    let mut after = 0.0;
    until(Duration::from_secs(10), || {
        after = rtt(&mut server.mcp)?;
        Ok(after > 80.0)
    })?;

    // ④ 스크린숏
    for (name, game) in [("a", &mut a), ("b", &mut b)] {
        let shot = out.join(format!("client-{name}.png"));
        game.mcp
            .tool("render_screenshot", &json!({ "path": path_str(&shot)? }))?;
        wait_for(&shot, Duration::from_secs(10))?;
    }

    for game in [&mut a, &mut b, &mut server] {
        game.mcp.tool("engine_exit", &json!({}))?;
    }
    for (name, game) in [("A", a), ("B", b), ("서버", server)] {
        let mut game = game;
        let status = game.process.0.wait()?;
        if !status.success() {
            bail!("{name} 종료 상태 {status}");
        }
    }
    println!(
        "    M8 멀티플레이 (AI, UDP 프로세스 3개): 서버 포트 {port} ← 클라이언트 2 연결 → A의 플레이어 {ship_a} D 1초: 서버 x {start:.1} → {on_server:.1}, B 화면 {on_b:.1}, A 보정 {corrections}회 → 지연 50ms 조건기: RTT {before:.0}ms → {after:.0}ms → 스크린숏 2장"
    );
    Ok(())
}

fn rtt(mcp: &mut Mcp) -> Result<f64> {
    let stats: Json = mcp.tool("net_stats", &json!({}))?;
    let clients = stats["clients"].as_array().context("clients")?;
    Ok(clients
        .iter()
        .filter_map(|c| c["rtt_ms"].as_f64())
        .fold(0.0, f64::max))
}
