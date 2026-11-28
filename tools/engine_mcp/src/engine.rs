//! 엔진 원격 제어 서버(JSON-RPC over TCP)에 붙는 클라이언트.

use std::fmt;
use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Value as Json, json};

/// 응답을 기다리는 최대 시간.
pub const TIMEOUT: Duration = Duration::from_secs(30);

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

/// 명령 호출 실패.
#[derive(Debug)]
pub enum CallError {
    /// 요청을 보내지 못했다 (연결이 이미 끊겼거나 쓰기 실패) → 엔진은 명령을 받지 않았다. 다시 연결해 보내도 된다.
    NotSent(String),
    /// 요청은 보냈지만 결과를 모른다 (응답 시간 초과, 응답 전에 연결 끊김) → 명령이 이미 실행됐을 수 있다. 다시 보내면 안 된다.
    Unknown(String),
}

impl fmt::Display for CallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotSent(message) => f.write_str(message),
            Self::Unknown(message) => write!(
                f,
                "{message} — 명령이 실행됐는지 알 수 없어 다시 보내지 않았습니다"
            ),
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
    /// 연결한다. `timeout` = 연결·응답을 기다리는 최대 시간.
    pub fn connect(target: &EngineTarget, timeout: Duration) -> Result<Self, String> {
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
        let writer = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), timeout)
            .map_err(|e| {
                format!("127.0.0.1:{port} 연결 실패 ({e}) — 게임이 종료됐을 수 있습니다")
            })?;
        writer
            .set_read_timeout(Some(timeout))
            .map_err(|e| e.to_string())?;
        let reader = BufReader::new(writer.try_clone().map_err(|e| e.to_string())?);
        Ok(Self {
            reader,
            writer,
            next_id: 1,
        })
    }

    /// 명령 하나를 보내고 응답을 기다린다. 바깥 `Err` = 연결 문제, 안쪽 `Err` = 명령 실패(JSON-RPC error 객체).
    pub fn call(&mut self, method: &str, params: &Json) -> Result<Result<Json, Json>, CallError> {
        if self.peer_closed() {
            return Err(CallError::NotSent("엔진이 연결을 끊었습니다".to_owned()));
        }
        let id = self.next_id;
        self.next_id += 1;
        let request = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        let mut line = request.to_string();
        line.push('\n');
        // 한 번에 쓴다: 일부만 쓰고 실패했으면 엔진은 완성된 줄을 받지 못했으므로 명령은 실행되지 않는다
        self.writer
            .write_all(line.as_bytes())
            .and_then(|()| self.writer.flush())
            .map_err(|e| CallError::NotSent(format!("보내기 실패: {e}")))?;
        loop {
            let mut line = String::new();
            let read = self
                .reader
                .read_line(&mut line)
                .map_err(|e| CallError::Unknown(format!("응답 대기 실패: {e}")))?;
            if read == 0 {
                return Err(CallError::Unknown(
                    "응답 전에 엔진이 연결을 끊었습니다".to_owned(),
                ));
            }
            let response: Json = serde_json::from_str(&line)
                .map_err(|e| CallError::Unknown(format!("응답이 JSON이 아닙니다: {e}")))?;
            if response["id"].as_u64() != Some(id) {
                continue; // 이전에 시간 초과로 버린 요청의 늦은 응답
            }
            return Ok(match response.get("error") {
                Some(error) => Err(error.clone()),
                None => Ok(response.get("result").cloned().unwrap_or(Json::Null)),
            });
        }
    }

    /// 상대가 이미 연결을 닫았는지 (보내기 전에 확인: 닫힌 연결에 쓰면 쓰기는 성공해도 명령은 가지 않는다).
    /// 읽지 않은 데이터(늦은 응답)가 있으면 살아 있는 것으로 본다.
    fn peer_closed(&mut self) -> bool {
        if !self.reader.buffer().is_empty() {
            return false;
        }
        if self.writer.set_nonblocking(true).is_err() {
            return true;
        }
        let mut probe = [0u8; 1];
        let closed = match self.writer.peek(&mut probe) {
            Ok(0) => true,
            Ok(_) => false,
            Err(error) => error.kind() != std::io::ErrorKind::WouldBlock,
        };
        if self.writer.set_nonblocking(false).is_err() {
            return true;
        }
        closed
    }
}
