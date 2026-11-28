//! `engine_mcp`: MCP(Model Context Protocol) 서버 ↔ 엔진 원격 제어(JSON-RPC) 브리지.
//!
//! ```text
//! Claude Code 등 MCP 클라이언트 ──(stdio, MCP)──► engine_mcp ──(TCP, JSON-RPC)──► 실행 중인 게임
//!                                                  │
//!                                                  └ 엔진의 cmd.list/cmd.describe를 읽어
//!                                                    명령 하나 = MCP 도구 하나로 노출 (time.step → time_step)
//! ```
//!
//! 엔진이 아직 안 떠 있어도 브리지는 시작된다. 그때는 `engine_status`·`engine_call` 도구만 보이고,
//! 엔진에 연결되면 `notifications/tools/list_changed`로 명령 도구 목록을 알린다.
//!
//! ```text
//! engine_mcp [--info <파일>] [--port <PORT>]
//!   --info   엔진이 쓴 주소 파일 (기본 .engine/remote.json — 게임을 --remote 0으로 띄우면 생김)
//!   --port   주소 파일 대신 포트를 직접 지정
//! ```
//!
//! 표준 출력은 MCP 메시지 전용이다. 진단 메시지는 표준 에러로만 쓴다.

mod engine;

use std::collections::HashMap;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use serde_json::{Value as Json, json};

use crate::engine::{CallError, Engine, EngineTarget, TIMEOUT};

/// 지원하는 MCP 프로토콜 버전 (최신부터).
const PROTOCOL_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

const INSTRUCTIONS: &str = "rustengine 게임 엔진 원격 제어. 명령은 게임 프레임 맨 앞에서 순서대로 실행되고, \
모든 결과에 실행 프레임 번호(frame)가 붙는다. 엔티티는 이름(Slime), 씬 키(hero/pet), ID(3v0) 중 무엇으로든 \
가리킬 수 있다. time_step 뒤에 보낸 명령은 단계 진행이 끝난 뒤 실행된다. 처음에는 engine_info와 world_query로 \
상태를 보고, 값을 바꾸기 전에 time_pause로 멈추면 결과가 재현 가능하다. 실패하면 code와 hint를 읽을 것.";

fn main() -> ExitCode {
    let target = match parse_args(std::env::args().skip(1)) {
        Ok(target) => target,
        Err(message) => {
            let _ = writeln!(io::stderr(), "engine_mcp: {message}");
            return ExitCode::from(2);
        }
    };
    let mut bridge = Bridge::new(target);
    let stdin = io::stdin();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        for message in bridge.handle(&line) {
            let mut out = io::stdout().lock();
            if writeln!(out, "{message}")
                .and_then(|()| out.flush())
                .is_err()
            {
                return ExitCode::SUCCESS;
            }
        }
    }
    ExitCode::SUCCESS
}

fn parse_args(args: impl Iterator<Item = String>) -> Result<EngineTarget, String> {
    let mut target = EngineTarget::InfoFile(PathBuf::from(".engine/remote.json"));
    let mut args = args;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--info" => {
                target = EngineTarget::InfoFile(PathBuf::from(
                    args.next().ok_or("--info 뒤에 파일 경로가 필요합니다")?,
                ));
            }
            "--port" => {
                let port = args.next().ok_or("--port 뒤에 포트가 필요합니다")?;
                target = EngineTarget::Port(
                    port.parse()
                        .map_err(|_| format!("포트가 숫자가 아닙니다: {port}"))?,
                );
            }
            other => return Err(format!("알 수 없는 인자: {other}")),
        }
    }
    Ok(target)
}

/// 엔진 명령 하나 = MCP 도구 하나.
struct ToolMap {
    tools: Vec<Json>,
    /// MCP 도구 이름 → 엔진 명령 이름.
    commands: HashMap<String, String>,
}

struct Bridge {
    target: EngineTarget,
    /// 연결·응답을 기다리는 최대 시간
    timeout: Duration,
    engine: Option<Engine>,
    tools: Option<ToolMap>,
    /// 클라이언트가 이미 본 도구 목록에 엔진 명령이 들어 있었는지.
    listed_engine_tools: bool,
}

impl Bridge {
    fn new(target: EngineTarget) -> Self {
        Self {
            target,
            timeout: TIMEOUT,
            engine: None,
            tools: None,
            listed_engine_tools: false,
        }
    }

    /// 메시지 한 줄을 처리하고 내보낼 메시지(응답, 알림)를 돌려준다.
    fn handle(&mut self, line: &str) -> Vec<Json> {
        let message: Json = match serde_json::from_str(line) {
            Ok(message) => message,
            Err(error) => {
                return vec![rpc_error(
                    &Json::Null,
                    -32700,
                    &format!("JSON이 아닙니다: {error}"),
                )];
            }
        };
        let method = message
            .get("method")
            .and_then(Json::as_str)
            .unwrap_or_default();
        let Some(id) = message.get("id").cloned() else {
            // 알림 (notifications/initialized 등): 응답하지 않는다.
            return Vec::new();
        };
        let params = message.get("params").cloned().unwrap_or(Json::Null);
        let result = match method {
            "initialize" => Ok(initialize(&params)),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(self.list_tools()),
            "tools/call" => Ok(self.call_tool(&params)),
            other => Err(rpc_error(
                &id,
                -32601,
                &format!("지원하지 않는 메서드: {other}"),
            )),
        };
        let mut out = vec![match result {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err(error) => error,
        }];
        // 연결된 뒤 처음으로 엔진 명령 목록을 알게 됐으면 클라이언트에게 다시 받아 가라고 알린다.
        if method == "tools/call" && self.tools.is_some() && !self.listed_engine_tools {
            out.push(json!({ "jsonrpc": "2.0", "method": "notifications/tools/list_changed" }));
        }
        out
    }

    fn engine(&mut self) -> Result<&mut Engine, String> {
        if self.engine.is_none() {
            self.engine = Some(Engine::connect(&self.target, self.timeout)?);
            // 다른 게임일 수 있다: 명령 목록을 다시 읽고, 클라이언트에게도 다시 받아 가라고 알린다
            self.tools = None;
            self.listed_engine_tools = false;
        }
        self.engine
            .as_mut()
            .ok_or_else(|| "엔진에 연결되지 않았습니다".to_owned())
    }

    /// 엔진 명령을 보낸다. 요청이 엔진에 가지 않았으면 (연결이 끊겼음) 한 번 다시 연결해 보낸다.
    /// 보낸 뒤의 실패(응답 시간 초과 등)는 다시 보내지 않는다 — 명령이 두 번 실행될 수 있다.
    fn send(&mut self, method: &str, params: &Json) -> Result<Result<Json, Json>, String> {
        match self.engine()?.call(method, params) {
            Ok(result) => return Ok(result),
            Err(CallError::Unknown(message)) => {
                // 이 연결의 상태를 믿을 수 없다 → 다음 명령은 새 연결로
                self.engine = None;
                return Err(CallError::Unknown(message).to_string());
            }
            Err(CallError::NotSent(_)) => self.engine = None,
        }
        self.engine()?.call(method, params).map_err(|e| {
            self.engine = None;
            e.to_string()
        })
    }

    fn load_tools(&mut self) -> Result<(), String> {
        if self.tools.is_some() {
            return Ok(());
        }
        let list = self
            .send("cmd.list", &Json::Null)?
            .map_err(|e| format!("cmd.list 실패: {e}"))?;
        let mut tools = Vec::new();
        let mut commands = HashMap::new();
        for command in list["commands"].as_array().into_iter().flatten() {
            let Some(name) = command["name"].as_str() else {
                continue;
            };
            let described = self
                .send("cmd.describe", &json!({ "name": name }))?
                .map_err(|e| format!("cmd.describe {name} 실패: {e}"))?;
            let access = described["access"].as_str().unwrap_or("write");
            let tool_name = name.replace('.', "_");
            tools.push(json!({
                "name": tool_name,
                "title": name,
                "description": format!(
                    "{}\n\n(엔진 명령 `{name}`, 등급: {access})",
                    described["description"].as_str().unwrap_or_default()
                ),
                "inputSchema": described["params"],
                "annotations": {
                    "readOnlyHint": access == "read",
                    "destructiveHint": access == "destructive",
                    "idempotentHint": access == "read",
                    "openWorldHint": false,
                },
            }));
            commands.insert(tool_name, name.to_owned());
        }
        self.tools = Some(ToolMap { tools, commands });
        Ok(())
    }

    fn list_tools(&mut self) -> Json {
        let mut tools = static_tools();
        if self.load_tools().is_ok()
            && let Some(map) = &self.tools
        {
            tools.extend(map.tools.iter().cloned());
            self.listed_engine_tools = true;
        }
        json!({ "tools": tools })
    }

    fn call_tool(&mut self, params: &Json) -> Json {
        let name = params["name"].as_str().unwrap_or_default();
        let arguments = params.get("arguments").cloned().unwrap_or(Json::Null);
        match name {
            "engine_status" => self.status(),
            "engine_call" => {
                let Some(command) = arguments["command"].as_str() else {
                    return tool_text("`command` 인자가 필요합니다 (예: \"engine.info\")", true);
                };
                let command = command.to_owned();
                let inner = arguments.get("params").cloned().unwrap_or(Json::Null);
                self.run(&command, &inner)
            }
            other => {
                let _ = self.load_tools();
                let command = self
                    .tools
                    .as_ref()
                    .and_then(|t| t.commands.get(other).cloned());
                match command {
                    Some(command) => self.run(&command, &arguments),
                    None => tool_text(
                        &format!(
                            "`{other}` 도구가 없습니다. 엔진이 실행 중인지 engine_status로 확인하세요"
                        ),
                        true,
                    ),
                }
            }
        }
    }

    fn run(&mut self, command: &str, params: &Json) -> Json {
        match self.send(command, params) {
            Ok(Ok(result)) => tool_json(&result, false),
            Ok(Err(error)) => {
                let data = &error["data"];
                let mut text = format!(
                    "{}: {}",
                    data["code"].as_str().unwrap_or("ERROR"),
                    error["message"].as_str().unwrap_or_default()
                );
                if let Some(hint) = data["hint"].as_str() {
                    text.push_str("\n힌트: ");
                    text.push_str(hint);
                }
                if let Some(frame) = data["frame"].as_u64() {
                    text = format!("{text}\n(프레임 {frame})");
                }
                tool_text(&text, true)
            }
            Err(message) => tool_text(&not_connected(&self.target, &message), true),
        }
    }

    fn status(&mut self) -> Json {
        match self.send("engine.info", &Json::Null) {
            Ok(Ok(info)) => {
                let _ = self.load_tools();
                let count = self.tools.as_ref().map_or(0, |t| t.tools.len());
                tool_json(
                    &json!({ "connected": true, "engine": info, "command_tools": count }),
                    false,
                )
            }
            Ok(Err(error)) => tool_json(&error, true),
            Err(message) => tool_text(&not_connected(&self.target, &message), true),
        }
    }
}

fn not_connected(target: &EngineTarget, message: &str) -> String {
    format!(
        "엔진에 연결할 수 없습니다: {message}\n\
         대상: {target}\n\
         게임을 원격 제어와 함께 실행하세요. 예: cargo run -p scene_demo -- --headless --remote 0"
    )
}

fn initialize(params: &Json) -> Json {
    let requested = params["protocolVersion"].as_str().unwrap_or_default();
    let version = PROTOCOL_VERSIONS
        .iter()
        .find(|v| **v == requested)
        .unwrap_or(&PROTOCOL_VERSIONS[0]);
    json!({
        "protocolVersion": version,
        "capabilities": { "tools": { "listChanged": true } },
        "serverInfo": { "name": "rustengine", "version": env!("CARGO_PKG_VERSION") },
        "instructions": INSTRUCTIONS,
    })
}

fn static_tools() -> Vec<Json> {
    vec![
        json!({
            "name": "engine_status",
            "description": "엔진 연결 상태와 엔진 정보. 연결이 안 되면 게임을 띄우는 방법을 알려준다.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
            "annotations": { "readOnlyHint": true, "openWorldHint": false },
        }),
        json!({
            "name": "engine_call",
            "description": "엔진 명령을 이름으로 직접 실행한다 (도구 목록에 아직 없는 명령용). \
                            명령 목록은 engine_call {\"command\": \"cmd.list\"}.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "command": { "type": "string", "description": "명령 이름 (예: time.step)" },
                    "params": { "description": "명령 인자 (객체)" },
                },
                "required": ["command"],
                "additionalProperties": false,
            },
            "annotations": { "openWorldHint": false },
        }),
    ]
}

fn tool_json(value: &Json, is_error: bool) -> Json {
    let text = serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string());
    let mut out = tool_text(&text, is_error);
    if value.is_object() {
        out["structuredContent"] = value.clone();
    }
    out
}

fn tool_text(text: &str, is_error: bool) -> Json {
    json!({ "content": [{ "type": "text", "text": text }], "isError": is_error })
}

fn rpc_error(id: &Json, code: i64, message: &str) -> Json {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::mpsc;

    use super::*;

    /// 가짜 엔진: 연결마다 `script(연결 번호, 메서드)`가 답을 정한다. 받은 (연결 번호, 메서드)를 `seen`으로 알린다.
    /// 답이 `None`이면 답하지 않고, `Some(Json::String("close"))`이면 빈 결과로 답한 뒤 연결을 닫는다.
    fn fake_engine(
        connections: usize,
        script: fn(usize, &str) -> Option<Json>,
    ) -> (u16, mpsc::Receiver<(usize, String)>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for index in 0..connections {
                let Ok((stream, _)) = listener.accept() else {
                    return;
                };
                serve(index, &stream, script, &tx);
            }
        });
        (port, rx)
    }

    fn serve(
        index: usize,
        stream: &TcpStream,
        script: fn(usize, &str) -> Option<Json>,
        tx: &mpsc::Sender<(usize, String)>,
    ) {
        let mut writer = stream.try_clone().unwrap();
        for line in BufReader::new(stream).lines() {
            let Ok(line) = line else { return };
            let request: Json = serde_json::from_str(&line).unwrap();
            let method = request["method"].as_str().unwrap_or_default().to_owned();
            let _ = tx.send((index, method.clone()));
            match script(index, &method) {
                Some(Json::String(s)) if s == "close" => {
                    let response = json!({ "jsonrpc": "2.0", "id": request["id"], "result": {} });
                    let _ = writeln!(writer, "{response}");
                    let _ = stream.shutdown(std::net::Shutdown::Both);
                    return;
                }
                Some(result) => {
                    let response =
                        json!({ "jsonrpc": "2.0", "id": request["id"], "result": result });
                    let _ = writeln!(writer, "{response}");
                }
                None => {}
            }
        }
    }

    fn bridge(port: u16) -> Bridge {
        let mut bridge = Bridge::new(EngineTarget::Port(port));
        bridge.timeout = Duration::from_millis(300);
        bridge
    }

    fn received(rx: &mpsc::Receiver<(usize, String)>) -> Vec<(usize, String)> {
        std::iter::from_fn(|| rx.recv_timeout(Duration::from_millis(300)).ok()).collect()
    }

    /// 응답 시간 초과는 다시 보내지 않는다 (명령이 이미 실행됐을 수 있다 → 두 번 실행).
    #[test]
    fn response_timeout_is_not_retried() {
        let (port, rx) = fake_engine(2, |_, method| (method != "time.step").then(|| json!({})));
        let mut bridge = bridge(port);
        let result = bridge.send("time.step", &json!({ "frames": 1 }));
        assert!(result.is_err(), "시간 초과는 실패로 알린다");
        let seen = received(&rx);
        assert_eq!(seen, vec![(0, "time.step".to_owned())], "한 번만 보냈다");
    }

    /// 보내기 전에 끊긴 연결(게임 재시작)은 다시 연결해서 보낸다.
    #[test]
    fn closed_connection_is_reconnected_before_sending() {
        let (port, rx) = fake_engine(2, |index, _| {
            Some(if index == 0 {
                Json::String("close".to_owned())
            } else {
                json!({ "ok": true })
            })
        });
        let mut bridge = bridge(port);
        assert!(bridge.send("engine.info", &Json::Null).is_ok());
        assert_eq!(received(&rx), vec![(0, "engine.info".to_owned())]);
        let result = bridge.send("world.query", &Json::Null);
        assert_eq!(result, Ok(Ok(json!({ "ok": true }))));
        assert_eq!(
            received(&rx),
            vec![(1, "world.query".to_owned())],
            "끊긴 연결로는 보내지 않고, 새 연결로 한 번"
        );
    }

    /// 다른 게임에 다시 연결하면 도구 목록이 바뀌었다고 알린다.
    #[test]
    fn reconnecting_announces_new_tool_list() {
        let script: fn(usize, &str) -> Option<Json> = |index, method| {
            let name = if index == 0 {
                "game_a.cmd"
            } else {
                "game_b.cmd"
            };
            Some(match method {
                "cmd.list" => json!({ "commands": [{ "name": name }] }),
                "cmd.describe" => json!({ "access": "read", "description": "", "params": {} }),
                // 첫 게임은 engine.info에 답한 뒤 종료한다
                "engine.info" if index == 0 => Json::String("close".to_owned()),
                _ => json!({}),
            })
        };
        let (port, rx) = fake_engine(2, script);
        let mut bridge = bridge(port);
        let request = |id: u64, method: &str, params: Json| {
            json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string()
        };
        let listed = bridge.handle(&request(1, "tools/list", Json::Null));
        assert!(listed[0].to_string().contains("game_a_cmd"));
        let status = json!({ "name": "engine_status", "arguments": {} });
        let out = bridge.handle(&request(2, "tools/call", status.clone()));
        assert_eq!(out.len(), 1, "같은 게임: 알림 없음");
        // 첫 게임이 닫혔다 → 다음 호출은 새 게임에 붙는다
        let _ = received(&rx);
        let out = bridge.handle(&request(3, "tools/call", status));
        assert!(
            out.iter()
                .any(|m| m["method"] == "notifications/tools/list_changed"),
            "새 게임의 도구 목록을 알린다: {out:?}"
        );
        let listed = bridge.handle(&request(4, "tools/list", Json::Null));
        assert!(listed[0].to_string().contains("game_b_cmd"));
    }
}
