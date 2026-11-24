//! 엔진 원격 제어 서버(JSON-RPC over TCP)에 붙는 클라이언트.

use std::fmt;
use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Value as Json, json};

/// 응답을 기다리는 최대 시간.
const TIMEOUT: Duration = Duration::from_secs(30);

/// 어디에 붙을지.
pub enum EngineTarget {
    /// 엔진이 쓴 주소 파일 (`.engine/remote.json`).
    InfoFile(PathBuf),
    /// 127.0.0.1의 포트.
    Port(u16),
}

impl fmt::Display for EngineTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InfoFile(path) => write!(f, "주소 파일 {}", path.display()),
            Self::Port(port) => write!(f, "127.0.0.1:{port}"),
        }
    }
}

/// 연결된 엔진.
pub struct Engine {
    reader: BufReader<TcpStream>,
    writer: TcpStream,
    next_id: u64,
}

impl Engine {
    /// 연결한다.
    pub fn connect(target: &EngineTarget) -> Result<Self, String> {
        let port = match target {
            EngineTarget::Port(port) => *port,
            EngineTarget::InfoFile(path) => {
                let text = std::fs::read_to_string(path)
                    .map_err(|e| format!("{}을(를) 읽을 수 없습니다 ({e})", path.display()))?;
                let info: Json =
                    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
                info["port"]
                    .as_u64()
                    .and_then(|p| u16::try_from(p).ok())
                    .ok_or_else(|| format!("{}에 port가 없습니다", path.display()))?
            }
        };
        let writer = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), TIMEOUT)
            .map_err(|e| {
                format!("127.0.0.1:{port} 연결 실패 ({e}) — 게임이 종료됐을 수 있습니다")
            })?;
        writer
            .set_read_timeout(Some(TIMEOUT))
            .map_err(|e| e.to_string())?;
        let reader = BufReader::new(writer.try_clone().map_err(|e| e.to_string())?);
        Ok(Self {
            reader,
            writer,
            next_id: 1,
        })
    }

    /// 명령 하나를 보내고 응답을 기다린다. 바깥 `Err` = 연결 문제, 안쪽 `Err` = 명령 실패(JSON-RPC error 객체).
    pub fn call(&mut self, method: &str, params: &Json) -> Result<Result<Json, Json>, String> {
        let id = self.next_id;
        self.next_id += 1;
        let request = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        writeln!(self.writer, "{request}")
            .and_then(|()| self.writer.flush())
            .map_err(|e| format!("보내기 실패: {e}"))?;
        loop {
            let mut line = String::new();
            let read = self
                .reader
                .read_line(&mut line)
                .map_err(|e| format!("응답 대기 실패: {e}"))?;
            if read == 0 {
                return Err("엔진이 연결을 끊었습니다".to_owned());
            }
            let response: Json =
                serde_json::from_str(&line).map_err(|e| format!("응답이 JSON이 아닙니다: {e}"))?;
            if response["id"].as_u64() != Some(id) {
                continue; // 이전에 시간 초과로 버린 요청의 늦은 응답
            }
            return Ok(match response.get("error") {
                Some(error) => Err(error.clone()),
                None => Ok(response.get("result").cloned().unwrap_or(Json::Null)),
            });
        }
    }
}
