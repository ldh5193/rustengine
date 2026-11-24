//! 명령 저널: 상태를 바꾼 명령을 프레임 번호와 함께 JSON Lines로 남기고, `--replay`로 다시 넣는다.
//!
//! UE 대응: 리플레이 시스템(`DemoNetDriver`)의 작은 버전.
//! 같은 시드 + 같은 저널이면 같은 결과가 나온다 (설계 §5.5).
//!
//! | 줄 | 언제 기록 | 재생 |
//! |---|---|---|
//! | `method` | 상태를 바꾼 명령 (원격·콘솔·인스펙터) | 같은 프레임에 같은 명령 |
//! | `dt` (µs) | 창 모드(실제 시계)의 매 프레임 | 그 프레임의 경과 시간으로 사용 → 헤드리스에서도 창 모드 실행과 같은 시간 흐름 |
//! | `input` | 창에서 들어온 실제 키보드·마우스 이벤트 | 같은 프레임에 같은 이벤트 (`engine_input`이 넣는다) |
//!
//! ```text
//! saved/journal/run-1795478055691-10584.jsonl   (유닉스ms-프로세스ID)
//! {"journal":2,"seed":0,"clock":"real"}
//! {"frame":2,"dt":16702}
//! {"frame":2,"input":[{"key":"W","down":true}]}
//! {"frame":212,"method":"time.pause","params":null}
//! {"frame":230,"method":"component.set","params":{"entity":"Slime","component":"Health","path":"max","value":50}}
//! ```

use std::collections::VecDeque;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use engine_platform::fs::OutputFile;
use serde_json::{Value as Json, json};

use crate::{CommandRequest, Source};

/// 저널 한 줄.
#[derive(Debug, Clone, PartialEq)]
pub struct JournalEntry {
    /// 실행된 프레임.
    pub frame: u64,
    /// 명령 이름.
    pub method: String,
    /// 인자.
    pub params: Json,
}

/// 실행 중 기록되는 저널 리소스. 첫 기록 때 파일을 만든다 (조회만 한 실행은 파일이 없다).
pub struct Journal {
    dir: PathBuf,
    header: Json,
    path: Option<PathBuf>,
    file: Option<BufWriter<OutputFile>>,
    count: usize,
    failed: bool,
}

impl Journal {
    /// `dir` 아래에 `run-<유닉스ms>-<pid>.jsonl`로 기록하는 저널.
    #[must_use]
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            header: json!({ "journal": 2 }),
            path: None,
            file: None,
            count: 0,
            failed: false,
        }
    }

    /// 기록한 파일 경로 (아직 기록이 없으면 `None`).
    #[must_use]
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// 기록한 명령 수.
    #[must_use]
    pub fn len(&self) -> usize {
        self.count
    }

    /// 기록이 없는지.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// 머리말에 남길 값 (시드·시계 방식). 첫 기록 전에 정한다.
    pub fn set_header(&mut self, key: &str, value: Json) {
        if let Some(map) = self.header.as_object_mut() {
            map.insert(key.to_owned(), value);
        }
    }

    /// 명령 하나를 기록한다. 쓰기 실패는 한 번만 경고하고 이후 기록을 멈춘다.
    pub fn record(&mut self, frame: u64, method: &str, params: &Json) {
        let line = json!({ "frame": frame, "method": method, "params": params });
        if self.write_line(format_args!("{line}")) {
            self.count += 1;
        }
    }

    /// 프레임 데이터 한 줄 (`{"frame":N,"<kind>":값}`) — 실제 입력(`input`) 등.
    pub fn record_data(&mut self, frame: u64, kind: &str, value: &Json) {
        let line = json!({ "frame": frame, kind: value });
        self.write_line(format_args!("{line}"));
    }

    /// 경과 시간 한 줄 (창 모드의 매 프레임 — 할당 없이 쓴다).
    pub fn record_delta(&mut self, frame: u64, micros: u64) {
        self.write_line(format_args!(r#"{{"frame":{frame},"dt":{micros}}}"#));
    }

    fn write_line(&mut self, line: std::fmt::Arguments<'_>) -> bool {
        if self.failed {
            return false;
        }
        if self.file.is_none() {
            let path = self.dir.join(format!(
                "run-{}-{}.jsonl",
                engine_platform::clock::unix_millis(),
                std::process::id()
            ));
            match engine_platform::fs::create_output_file(&path) {
                Ok(file) => {
                    let mut file = BufWriter::new(file);
                    let _ = writeln!(file, "{}", self.header);
                    tracing::info!(path = %path.display(), "명령 저널 기록 시작");
                    self.file = Some(file);
                    self.path = Some(path);
                }
                Err(error) => {
                    tracing::warn!(path = %path.display(), %error, "명령 저널을 만들 수 없습니다");
                    self.failed = true;
                    return false;
                }
            }
        }
        if let Some(file) = &mut self.file {
            let written = writeln!(file, "{line}").and_then(|()| file.flush());
            if let Err(error) = written {
                tracing::warn!(%error, "명령 저널 쓰기 실패 — 기록을 멈춥니다");
                self.failed = true;
                return false;
            }
        }
        true
    }
}

/// 재생할 저널. `--replay <파일>`로 넣는다.
#[derive(Debug, Default)]
pub struct Replay {
    entries: VecDeque<JournalEntry>,
    /// 프레임 데이터 (`dt`, `input`): (프레임, 종류, 값), 프레임 순.
    data: VecDeque<(u64, String, Json)>,
    /// 머리말 (`{"journal":2,"seed":..}`).
    header: Json,
    /// 마지막 기록의 프레임.
    last_frame: u64,
}

impl Replay {
    /// 저널 파일을 읽는다.
    ///
    /// # Errors
    /// 파일을 읽을 수 없거나 줄이 잘못됐으면 `줄 번호: 원인`.
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = engine_platform::fs::read_text(path).map_err(|e| e.to_string())?;
        Self::parse(&text)
    }

    /// 저널 텍스트를 해석한다. `method`가 없는 줄(머리말)은 건너뛴다.
    ///
    /// # Errors
    /// JSON이 아니거나 `frame`이 없는 줄이 있으면 `줄 번호: 원인`.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut replay = Self::default();
        for (index, line) in text.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let mut value: Json =
                serde_json::from_str(line).map_err(|e| format!("{}: {e}", index + 1))?;
            if value.get("journal").is_some() {
                replay.header = value;
                continue;
            }
            let frame = value
                .get("frame")
                .and_then(Json::as_u64)
                .ok_or_else(|| format!("{}: frame이 없습니다", index + 1))?;
            replay.last_frame = replay.last_frame.max(frame);
            if let Some(method) = value.get("method").and_then(Json::as_str) {
                replay.entries.push_back(JournalEntry {
                    frame,
                    method: method.to_owned(),
                    params: value.get("params").cloned().unwrap_or(Json::Null),
                });
            } else if let Some(map) = value.as_object_mut() {
                map.remove("frame");
                for (kind, data) in std::mem::take(map) {
                    replay.data.push_back((frame, kind, data));
                }
            }
        }
        Ok(replay)
    }

    /// 머리말 값 (`seed`, `clock`).
    #[must_use]
    pub fn header(&self, key: &str) -> Option<&Json> {
        self.header.get(key)
    }

    /// 마지막 기록의 프레임 (재생이 끝나는 프레임).
    #[must_use]
    pub fn last_frame(&self) -> u64 {
        self.last_frame
    }

    /// 이 프레임의 `kind` 데이터를 꺼낸다 (지난 프레임의 남은 데이터는 버린다).
    pub fn take_data(&mut self, frame: u64, kind: &str) -> Option<Json> {
        while self.data.front().is_some_and(|(f, _, _)| *f < frame) {
            self.data.pop_front();
        }
        let index = self
            .data
            .iter()
            .take_while(|(f, _, _)| *f == frame)
            .position(|(_, k, _)| k == kind)?;
        self.data.remove(index).map(|(_, _, value)| value)
    }

    /// 남은 명령 수.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// 명령을 다 재생했는지 (프레임 데이터는 [`Replay::last_frame`]까지).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub(crate) fn is_due(&self, frame: u64) -> bool {
        self.entries.front().is_some_and(|e| e.frame <= frame)
    }

    pub(crate) fn pop_due(&mut self, frame: u64) -> Option<CommandRequest> {
        if self.entries.front()?.frame > frame {
            return None;
        }
        let entry = self.entries.pop_front()?;
        Some(CommandRequest {
            method: entry.method,
            params: entry.params,
            source: Source::Replay,
            reply: None,
        })
    }
}
