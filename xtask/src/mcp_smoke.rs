//! M2 완료 기준을 그대로 자동화한 스모크 테스트:
//! "AI 에이전트가 MCP로 게임을 멈추고, 엔티티를 찾아 값을 바꾸고, 1프레임 진행시키고, 로그를 확인한다."
//!
//! ```text
//! scene_demo --headless --remote 0 ◄──TCP── engine_mcp ◄──stdio(MCP)── 이 테스트 (= AI 에이전트 역할)
//!      │ 명령 저널
//!      └► scene_demo --replay 저널 → 저장된 씬이 글자 하나까지 같은지 확인 (결정성)
//! ```

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde_json::{Value as Json, json};

use crate::{cargo, path_str, single_file};

/// 테스트가 실패해도 게임 프로세스가 남지 않게 한다.
pub(crate) struct KillOnDrop(pub(crate) Child);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub(crate) struct Mcp {
    _child: KillOnDrop,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
}

impl Mcp {
    pub(crate) fn request(&mut self, method: &str, params: &Json) -> Result<Json> {
        let id = self.next_id;
        self.next_id += 1;
        let message = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        writeln!(self.stdin, "{message}")?;
        self.stdin.flush()?;
        loop {
            let mut line = String::new();
            if self.stdout.read_line(&mut line)? == 0 {
                bail!("engine_mcp가 응답 없이 끝남 ({method})");
            }
            let response: Json = serde_json::from_str(&line)?;
            if response["id"].as_u64() == Some(id) {
                if let Some(error) = response.get("error") {
                    bail!("{method} → MCP 에러 {error}");
                }
                return Ok(response["result"].clone());
            }
            // 알림(notifications/tools/list_changed)은 건너뛴다.
        }
    }

    pub(crate) fn notify(&mut self, method: &str) -> Result<()> {
        writeln!(
            self.stdin,
            "{}",
            json!({ "jsonrpc": "2.0", "method": method })
        )?;
        Ok(self.stdin.flush()?)
    }

    /// 도구를 호출하고 결과 JSON(structuredContent)을 돌려준다. 실패면 에러.
    pub(crate) fn tool(&mut self, name: &str, arguments: &Json) -> Result<Json> {
        let result = self.request(
            "tools/call",
            &json!({ "name": name, "arguments": arguments }),
        )?;
        if result["isError"] == true {
            bail!("{name} 실패: {}", result["content"][0]["text"]);
        }
        Ok(result["structuredContent"].clone())
    }
}

pub(crate) fn exe(root: &Path, name: &str) -> PathBuf {
    root.join("target")
        .join("debug")
        .join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
}

pub(crate) fn wait_for(path: &Path, timeout: Duration) -> Result<()> {
    let started = Instant::now();
    while !path.exists() {
        if started.elapsed() > timeout {
            bail!("{}이(가) {timeout:?} 안에 생기지 않음", path.display());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

struct Paths {
    info: PathBuf,
    journal_dir: PathBuf,
    live: PathBuf,
    replayed: PathBuf,
    logs: PathBuf,
    crashes: PathBuf,
}

impl Paths {
    fn game(&self, root: &Path) -> Result<Command> {
        let mut cmd = Command::new(exe(root, "scene_demo"));
        cmd.args(["--headless", "--log-dir", path_str(&self.logs)?])
            .args(["--crash-dir", path_str(&self.crashes)?])
            .current_dir(root)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        Ok(cmd)
    }
}

pub fn run(root: &Path, out: &Path) -> Result<()> {
    cargo(
        root,
        &["build", "--quiet", "-p", "scene_demo", "-p", "engine_mcp"],
    )?;
    let out = out.join("mcp");
    let paths = Paths {
        info: out.join("remote.json"),
        journal_dir: out.join("journal"),
        live: out.join("live.scene.ron"),
        replayed: out.join("replay.scene.ron"),
        logs: out.join("logs"),
        crashes: out.join("crashes"),
    };

    // 1) 게임을 원격 제어와 함께 띄운다 (실시간 속도).
    let mut game = paths.game(root)?;
    game.args(["--remote", "0", "--remote-info", path_str(&paths.info)?])
        .args(["--journal-dir", path_str(&paths.journal_dir)?])
        .args(["--save", path_str(&paths.live)?]);
    let mut game = KillOnDrop(game.spawn().context("scene_demo 실행 실패")?);
    wait_for(&paths.info, Duration::from_secs(20))?;

    // 2) MCP 브리지를 띄우고 AI 에이전트처럼 대화한다.
    let mut mcp = start_bridge(root, &paths.info)?;
    converse(&mut mcp)?;
    let status = game.0.wait()?;
    if !status.success() || !paths.live.exists() {
        bail!(
            "engine_exit 후 게임 종료 상태 {status}, 저장 {}",
            paths.live.exists()
        );
    }

    // 3) 저널 재생 → 같은 결과인지.
    replay_matches(root, &paths, &out)
}

pub(crate) fn start_bridge(root: &Path, info: &Path) -> Result<Mcp> {
    let mut bridge = Command::new(exe(root, "engine_mcp"))
        .args(["--info", path_str(info)?])
        .current_dir(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("engine_mcp 실행 실패")?;
    let stdin = bridge.stdin.take().context("stdin")?;
    let stdout = BufReader::new(bridge.stdout.take().context("stdout")?);
    Ok(Mcp {
        _child: KillOnDrop(bridge),
        stdin,
        stdout,
        next_id: 1,
    })
}

/// 완료 기준 시나리오: 멈춤 → 찾기 → 값 변경 → 1프레임 → 확인 → 로그 → 종료.
fn converse(mcp: &mut Mcp) -> Result<()> {
    let init = mcp.request(
        "initialize",
        &json!({ "protocolVersion": "2025-06-18", "capabilities": {},
                 "clientInfo": { "name": "xtask-smoke", "version": "0" } }),
    )?;
    if init["serverInfo"]["name"] != "rustengine" {
        bail!("initialize 응답이 이상함: {init}");
    }
    mcp.notify("notifications/initialized")?;
    let tools = mcp.request("tools/list", &json!({}))?;
    let names: Vec<&str> = tools["tools"]
        .as_array()
        .context("tools")?
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    for needed in [
        "time_pause",
        "world_query",
        "component_set",
        "time_step",
        "log_tail",
    ] {
        if !names.contains(&needed) {
            bail!("MCP 도구 목록에 {needed}가 없음: {names:?}");
        }
    }
    let tool_count = names.len();

    let paused = mcp.tool("time_pause", &json!({}))?;
    let found = mcp.tool("world_query", &json!({ "with": ["Poison"] }))?;
    if found["entities"][0]["name"] != "Slime" {
        bail!("중독된 엔티티를 찾지 못함: {found}");
    }
    mcp.tool(
        "component_set",
        &json!({ "entity": "Slime", "component": "Health", "value": { "current": 50, "max": 50 } }),
    )?;
    let step = mcp.tool("time_step", &json!({ "frames": 1 }))?;
    let after = mcp.tool("entity_get", &json!({ "entity": "Slime" }))?;
    let hp = after["components"]["Health"]["current"]
        .as_f64()
        .context("Health.current")?;
    // 1프레임 = 고정 틱 1회: 50 - 4 × (1/60) = 49.933334 (f32)
    if (hp - 49.933_334).abs() > 1e-4 {
        bail!("1프레임 진행 후 체력이 예상과 다름: {hp}");
    }
    let logs = mcp.tool(
        "log_tail",
        &json!({ "target": "command", "contains": "component.set" }),
    )?;
    if logs["count"].as_u64().unwrap_or(0) == 0 {
        bail!("log_tail에 component.set 기록이 없음: {logs}");
    }
    mcp.tool("engine_exit", &json!({}))?;
    println!(
        "    MCP 시나리오: 도구 {tool_count}개, 멈춤(f{}) → Slime 찾기 → Health 50/50 → 1프레임(f{}) → 체력 {hp} → 로그 확인 → 종료",
        paused["frame"], step["first_frame"],
    );
    Ok(())
}

/// 헤드리스 고정 시간 + 같은 시드 + 같은 명령 = 같은 씬.
fn replay_matches(root: &Path, paths: &Paths, out: &Path) -> Result<()> {
    let journal = single_file(&paths.journal_dir)?;
    let mut replay = paths.game(root)?;
    replay
        .args(["--replay", path_str(&journal)?])
        .args(["--journal-dir", path_str(&out.join("journal_replay"))?])
        .args(["--save", path_str(&paths.replayed)?]);
    let status = replay.status().context("재생 실행 실패")?;
    let a = std::fs::read_to_string(&paths.live)?;
    let b = std::fs::read_to_string(&paths.replayed).unwrap_or_default();
    if !status.success() || a != b {
        bail!("저널 재생 결과가 다름 ({status}):\n--- live\n{a}\n--- replay\n{b}");
    }
    let lines = std::fs::read_to_string(&journal)?.lines().count() - 1;
    println!("    저널 재생: 명령 {lines}개 → 저장된 씬이 실시간 실행과 글자 하나까지 같음");
    Ok(())
}
