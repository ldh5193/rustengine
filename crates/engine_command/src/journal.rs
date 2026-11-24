//! 명령 저널: 상태를 바꾼 명령을 프레임 번호와 함께 JSON Lines로 남기고, `--replay`로 다시 넣는다.
//!
//! UE 대응: 리플레이 시스템(`DemoNetDriver`)의 아주 작은 버전 — 입력 대신 **명령**을 기록한다.
//! 헤드리스(고정 시간) + 같은 시드 + 같은 저널이면 같은 결과가 나온다 (설계 §5.5).
//!
//! ```text
//! saved/journal/run-1795478055691-10584.jsonl   (유닉스ms-프로세스ID)
//! {"journal":1}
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

    /// 명령 하나를 기록한다. 쓰기 실패는 한 번만 경고하고 이후 기록을 멈춘다.
    pub fn record(&mut self, frame: u64, method: &str, params: &Json) {
        if self.failed {
            return;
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
                    let _ = writeln!(file, "{}", json!({ "journal": 1 }));
                    tracing::info!(path = %path.display(), "명령 저널 기록 시작");
                    self.file = Some(file);
                    self.path = Some(path);
                }
                Err(error) => {
                    tracing::warn!(path = %path.display(), %error, "명령 저널을 만들 수 없습니다");
                    self.failed = true;
                    return;
                }
            }
        }
        let line = json!({ "frame": frame, "method": method, "params": params });
        if let Some(file) = &mut self.file {
            let written = writeln!(file, "{line}").and_then(|()| file.flush());
            if let Err(error) = written {
                tracing::warn!(%error, "명령 저널 쓰기 실패 — 기록을 멈춥니다");
                self.failed = true;
                return;
            }
        }
        self.count += 1;
    }
}

/// 재생할 저널. `--replay <파일>`로 넣는다.
#[derive(Debug, Default)]
pub struct Replay {
    entries: VecDeque<JournalEntry>,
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
        let mut entries = VecDeque::new();
        for (index, line) in text.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let value: Json =
                serde_json::from_str(line).map_err(|e| format!("{}: {e}", index + 1))?;
            let Some(method) = value.get("method").and_then(Json::as_str) else {
                continue;
            };
            let frame = value
                .get("frame")
                .and_then(Json::as_u64)
                .ok_or_else(|| format!("{}: frame이 없습니다", index + 1))?;
            entries.push_back(JournalEntry {
                frame,
                method: method.to_owned(),
                params: value.get("params").cloned().unwrap_or(Json::Null),
            });
        }
        Ok(Self { entries })
    }

    /// 남은 명령 수.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// 다 재생했는지.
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
