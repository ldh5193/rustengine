use std::io::{self, BufRead, BufReader, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use engine_command::{
    CommandRequest, CommandResponse, CommandSender, Json, Reply, Source, codes, json,
};

/// JSON-RPC 표준 에러 코드.
mod rpc {
    pub const PARSE_ERROR: i64 = -32700;
    pub const INVALID_REQUEST: i64 = -32600;
    pub const METHOD_NOT_FOUND: i64 = -32601;
    pub const INVALID_PARAMS: i64 = -32602;
    /// 명령이 돌려준 실패 (자세한 코드는 `data.code`).
    pub const COMMAND_FAILED: i64 = -32000;
}

/// 요청 한 줄의 최대 길이 (바이트). 넘으면 에러로 답하고 연결을 끊는다 (끝없는 줄로 메모리를 다 쓰지 않도록).
pub const MAX_LINE: usize = 16 * 1024 * 1024;

/// 실행 중인 원격 서버 (리소스). 리스너 스레드는 프로세스가 끝날 때 함께 끝난다.
#[derive(Debug)]
pub struct RemoteServer {
    addr: SocketAddr,
}

impl RemoteServer {
    /// 127.0.0.1:`port`에서 연결을 받기 시작한다. `port`가 0이면 OS가 빈 포트를 고른다.
    /// 실제 주소를 `info_path`에 JSON으로 적는다.
    ///
    /// # Errors
    /// 포트를 열 수 없거나 스레드를 만들 수 없으면 I/O 에러.
    pub fn start(port: u16, sender: CommandSender, info_path: &Path) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
        let addr = listener.local_addr()?;
        let info = json!({
            "protocol": "jsonrpc-2.0+ndjson",
            "host": "127.0.0.1",
            "port": addr.port(),
            "pid": std::process::id(),
        });
        engine_platform::fs::write_output_file(info_path, format!("{info:#}\n").as_bytes())?;
        engine_platform::thread::spawn_named("remote-accept", move || {
            accept_loop(&listener, &sender);
        })?;
        Ok(Self { addr })
    }

    /// 서버 주소.
    #[must_use]
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }
}

fn accept_loop(listener: &TcpListener, sender: &CommandSender) {
    for stream in listener.incoming() {
        let stream = match stream {
            Ok(stream) => stream,
            Err(error) => {
                tracing::warn!(%error, "원격 연결 수락 실패");
                continue;
            }
        };
        let peer = stream
            .peer_addr()
            .map_or_else(|_| "?".to_owned(), |a| a.to_string());
        tracing::info!(%peer, "원격 연결");
        let sender = sender.clone();
        let spawned = engine_platform::thread::spawn_named("remote-conn", move || {
            if let Err(error) = serve(stream, &sender) {
                tracing::debug!(%error, "원격 연결 종료 (오류)");
            }
            tracing::info!(%peer, "원격 연결 끊김");
        });
        if let Err(error) = spawned {
            tracing::warn!(%error, "원격 연결 스레드를 만들 수 없습니다");
        }
    }
}

/// [`read_line_limited`]의 결과.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum LineRead {
    /// 한 줄을 읽었다 (끝의 `\n`·`\r\n`은 뺀다)
    Line(String),
    /// 연결이 끝났다
    Eof,
    /// 줄이 `max`바이트를 넘었다
    TooLong,
}

/// 줄 하나를 읽되 `max`바이트를 넘으면 멈춘다 (`BufRead::lines`에는 길이 제한이 없다).
/// UTF-8이 아닌 바이트는 대체 문자로 바꾼다 (JSON 파싱에서 에러가 된다).
///
/// # Errors
/// 읽기 실패.
pub(crate) fn read_line_limited(reader: &mut impl BufRead, max: usize) -> io::Result<LineRead> {
    let mut line = Vec::new();
    loop {
        let available = match reader.fill_buf() {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        if available.is_empty() {
            return Ok(if line.is_empty() {
                LineRead::Eof
            } else {
                LineRead::Line(finish_line(line))
            });
        }
        let newline = available.iter().position(|b| *b == b'\n');
        let content = newline.unwrap_or(available.len());
        if line.len() + content > max {
            return Ok(LineRead::TooLong);
        }
        let take = newline.map_or(content, |i| i + 1);
        line.extend_from_slice(&available[..take]);
        reader.consume(take);
        if newline.is_some() {
            return Ok(LineRead::Line(finish_line(line)));
        }
    }
}

fn finish_line(mut line: Vec<u8>) -> String {
    if line.last() == Some(&b'\n') {
        line.pop();
        if line.last() == Some(&b'\r') {
            line.pop();
        }
    }
    String::from_utf8(line).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

fn serve(stream: TcpStream, sender: &CommandSender) -> io::Result<()> {
    let writer = Arc::new(Mutex::new(stream.try_clone()?));
    let mut reader = BufReader::new(stream);
    loop {
        let line = match read_line_limited(&mut reader, MAX_LINE)? {
            LineRead::Line(line) => line,
            LineRead::Eof => return Ok(()),
            LineRead::TooLong => {
                let text = error_response(
                    &Json::Null,
                    rpc::INVALID_REQUEST,
                    &format!("요청 줄이 {MAX_LINE}바이트를 넘습니다 — 연결을 끊습니다"),
                    None,
                );
                let mut stream = writer.lock().unwrap_or_else(PoisonError::into_inner);
                let _ = writeln!(stream, "{text}").and_then(|()| stream.flush());
                tracing::warn!(
                    max = MAX_LINE,
                    "원격 요청 줄이 너무 깁니다 — 연결을 끊습니다"
                );
                return Ok(());
            }
        };
        if line.trim().is_empty() {
            continue;
        }
        let out = Arc::clone(&writer);
        let immediate = handle_line(
            &line,
            sender,
            Box::new(move |text: String| {
                let mut stream = out.lock().unwrap_or_else(PoisonError::into_inner);
                // 상대가 이미 끊었으면 쓸 곳이 없다. 연결 스레드가 읽기 실패로 정리한다.
                let _ = writeln!(stream, "{text}").and_then(|()| stream.flush());
            }),
        );
        if let Some(text) = immediate {
            let mut stream = writer.lock().unwrap_or_else(PoisonError::into_inner);
            writeln!(stream, "{text}")?;
            stream.flush()?;
        }
    }
}

/// 응답 한 줄을 보내는 콜백.
pub type SendLine = Box<dyn FnOnce(String) + Send>;

/// JSON-RPC 요청 한 줄을 처리한다. 요청 형식이 틀렸으면 바로 보낼 에러 응답을 돌려주고,
/// 맞으면 명령 큐에 넣는다 (응답은 명령이 실행된 프레임에 `send`로 나간다).
/// 알림(`id` 없음)은 실행만 하고 응답하지 않는다.
#[must_use]
pub fn handle_line(line: &str, sender: &CommandSender, send: SendLine) -> Option<String> {
    let request: Json = match serde_json::from_str(line) {
        Ok(value) => value,
        Err(error) => {
            return Some(error_response(
                &Json::Null,
                rpc::PARSE_ERROR,
                &format!("JSON이 아닙니다: {error}"),
                None,
            ));
        }
    };
    let id = request.get("id").cloned();
    let Some(method) = request.get("method").and_then(Json::as_str) else {
        return Some(error_response(
            id.as_ref().unwrap_or(&Json::Null),
            rpc::INVALID_REQUEST,
            "`method`가 없습니다 (배치 요청은 지원하지 않음)",
            None,
        ));
    };
    let params = request.get("params").cloned().unwrap_or(Json::Null);
    let reply: Option<Reply> = id.map(|id| -> Reply {
        Box::new(move |response: CommandResponse| send(response_text(&id, response)))
    });
    sender.send(CommandRequest {
        method: method.to_owned(),
        params,
        source: Source::Remote,
        reply,
    });
    None
}

fn response_text(id: &Json, response: CommandResponse) -> String {
    match response.result {
        Ok(mut result) => {
            if let Json::Object(map) = &mut result {
                map.entry("frame").or_insert(json!(response.frame));
            }
            json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string()
        }
        Err(error) => {
            let code = match error.code {
                codes::UNKNOWN_COMMAND => rpc::METHOD_NOT_FOUND,
                codes::INVALID_ARGS => rpc::INVALID_PARAMS,
                _ => rpc::COMMAND_FAILED,
            };
            let data = json!({ "code": error.code, "hint": error.hint, "frame": response.frame });
            error_response(id, code, &error.message, Some(data))
        }
    }
}

fn error_response(id: &Json, code: i64, message: &str, data: Option<Json>) -> String {
    let mut error = json!({ "code": code, "message": message });
    if let Some(data) = data {
        error["data"] = data;
    }
    json!({ "jsonrpc": "2.0", "id": id, "error": error }).to_string()
}
