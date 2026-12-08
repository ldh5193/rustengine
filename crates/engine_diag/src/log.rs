//! 구조화 로그: 콘솔 + JSON Lines 파일 + 메모리 링버퍼.

use engine_platform::time::Instant;
use std::collections::VecDeque;
use std::fmt;
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use engine_platform::fs::OutputFile;
use serde::Serialize;
use serde_json::{Map, Value};
use tracing::field::{Field, Visit};
use tracing::{Event, Subscriber};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::fmt::format::Writer;
use tracing_subscriber::fmt::time::FormatTime;
use tracing_subscriber::layer::{Context, Layer, SubscriberExt};
use tracing_subscriber::util::SubscriberInitExt;

use crate::DiagError;

/// 기본 로그 필터. 외부 그래픽스 크레이트의 장황한 로그는 경고 이상만.
pub const DEFAULT_FILTER: &str = "info,wgpu_core=warn,wgpu_hal=warn,naga=warn";

/// 로그 설정.
#[derive(Debug, Clone)]
pub struct LogConfig {
    /// 필터 문자열 (`RUST_LOG` 형식). 환경 변수 `RUST_LOG`가 있으면 그쪽이 우선.
    pub filter: String,
    /// 콘솔(stderr) 출력 여부.
    pub console: bool,
    /// JSON Lines 파일 경로. `None`이면 파일을 쓰지 않는다.
    pub json_path: Option<PathBuf>,
    /// 메모리 링버퍼에 보관할 최근 로그 개수.
    pub ring_capacity: usize,
}

impl Default for LogConfig {
    fn default() -> Self {
        Self {
            filter: DEFAULT_FILTER.to_owned(),
            console: true,
            json_path: None,
            ring_capacity: 1024,
        }
    }
}

/// 로그 한 줄. JSON Lines 파일과 링버퍼에 같은 모양으로 저장된다.
#[derive(Debug, Clone, Serialize)]
pub struct LogRecord {
    /// 로그가 찍힌 프레임 번호.
    pub frame: u64,
    /// 프로세스 시작 후 경과 시간(ms, 벽시계).
    pub elapsed_ms: u64,
    /// `ERROR` / `WARN` / `INFO` / `DEBUG` / `TRACE`.
    pub level: &'static str,
    /// 로그를 낸 모듈 경로.
    pub target: String,
    /// 메시지 본문.
    pub message: String,
    /// 구조화 필드 (`tick = 60` 같은 키-값).
    #[serde(skip_serializing_if = "Map::is_empty")]
    pub fields: Map<String, Value>,
}

struct LogRing {
    records: Mutex<VecDeque<LogRecord>>,
    capacity: usize,
}

impl LogRing {
    fn push(&self, record: LogRecord) {
        let mut records = self.records.lock().unwrap_or_else(PoisonError::into_inner);
        if records.len() == self.capacity {
            records.pop_front();
        }
        records.push_back(record);
    }

    fn recent(&self, n: usize) -> Vec<LogRecord> {
        let records = self.records.lock().unwrap_or_else(PoisonError::into_inner);
        let skip = records.len().saturating_sub(n);
        records.iter().skip(skip).cloned().collect()
    }
}

static RING: OnceLock<Arc<LogRing>> = OnceLock::new();

/// 링버퍼에서 최근 로그를 최대 `n`개 돌려준다 (오래된 것부터). 로깅 초기화 전이면 빈 목록.
#[must_use]
pub fn recent_logs(n: usize) -> Vec<LogRecord> {
    RING.get().map_or_else(Vec::new, |ring| ring.recent(n))
}

struct FrameTimer;

impl FormatTime for FrameTimer {
    fn format_time(&self, w: &mut Writer<'_>) -> fmt::Result {
        write!(w, "f{:>6}", crate::frame())
    }
}

#[derive(Default)]
struct FieldVisitor {
    message: String,
    fields: Map<String, Value>,
}

impl FieldVisitor {
    fn put(&mut self, field: &Field, value: Value) {
        if field.name() == "message" {
            self.message = match value {
                Value::String(s) => s,
                other => other.to_string(),
            };
        } else {
            self.fields.insert(field.name().to_owned(), value);
        }
    }
}

impl Visit for FieldVisitor {
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        self.put(field, Value::String(format!("{value:?}")));
    }
    fn record_str(&mut self, field: &Field, value: &str) {
        self.put(field, Value::String(value.to_owned()));
    }
    fn record_i64(&mut self, field: &Field, value: i64) {
        self.put(field, Value::from(value));
    }
    fn record_u64(&mut self, field: &Field, value: u64) {
        self.put(field, Value::from(value));
    }
    fn record_f64(&mut self, field: &Field, value: f64) {
        let number = serde_json::Number::from_f64(value).map_or(Value::Null, Value::Number);
        self.put(field, number);
    }
    fn record_bool(&mut self, field: &Field, value: bool) {
        self.put(field, Value::Bool(value));
    }
}

static JSON: OnceLock<Mutex<BufWriter<OutputFile>>> = OnceLock::new();

/// 버퍼에 남은 JSON 로그를 파일로 내보낸다.
pub fn flush_logs() {
    if let Some(json) = JSON.get() {
        let mut file = json.lock().unwrap_or_else(PoisonError::into_inner);
        // flush 실패를 알릴 곳이 없다.
        let _ = file.flush();
    }
}

struct EngineLayer {
    ring: Arc<LogRing>,
    start: Instant,
}

impl<S: Subscriber> Layer<S> for EngineLayer {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let mut visitor = FieldVisitor::default();
        event.record(&mut visitor);
        let meta = event.metadata();
        let record = LogRecord {
            frame: crate::frame(),
            elapsed_ms: u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX),
            level: meta.level().as_str(),
            target: meta.target().to_owned(),
            message: visitor.message,
            fields: visitor.fields,
        };
        if let Some(json) = JSON.get()
            && let Ok(line) = serde_json::to_string(&record)
        {
            let mut file = json.lock().unwrap_or_else(PoisonError::into_inner);
            // 로그 쓰기 실패는 다시 로그로 남길 수 없다.
            let _ = writeln!(file, "{line}");
            // 매 줄 flush는 비싸므로 경고 이상만 즉시 내보낸다.
            if *meta.level() <= tracing::Level::WARN {
                let _ = file.flush();
            }
        }
        self.ring.push(record);
    }
}

/// 전역 로깅을 초기화한다. 프로세스당 한 번만 호출할 수 있다.
///
/// # Errors
/// 필터 문자열이 잘못됐거나, JSON 파일을 만들 수 없거나, 이미 초기화됐으면 에러.
pub fn init_logging(config: &LogConfig) -> Result<(), DiagError> {
    let filter = EnvFilter::try_from_default_env()
        .or_else(|_| EnvFilter::try_new(&config.filter))
        .map_err(|e| DiagError::Filter(e.to_string()))?;

    // 파일을 만들 수 없는 곳(웹)에서도 콘솔 로그는 켠다.
    let mut json_error = None;
    if let Some(path) = &config.json_path {
        match engine_platform::fs::create_output_file(path) {
            Ok(file) => JSON
                .set(Mutex::new(BufWriter::new(file)))
                .map_err(|_| DiagError::AlreadyInitialized)?,
            Err(error) => json_error = Some(error),
        }
    }

    let ring = Arc::new(LogRing {
        records: Mutex::new(VecDeque::with_capacity(config.ring_capacity)),
        capacity: config.ring_capacity.max(1),
    });
    RING.set(Arc::clone(&ring))
        .map_err(|_| DiagError::AlreadyInitialized)?;

    let console = config.console.then(|| {
        tracing_subscriber::fmt::layer()
            .with_timer(FrameTimer)
            // 터미널일 때만 색상을 쓴다.
            .with_ansi(engine_platform::console::is_terminal())
            .with_writer(engine_platform::console::writer)
            // 계측 구간(`profile_scope!`)은 콘솔에서 뺀다.
            .with_filter(tracing_subscriber::filter::filter_fn(|meta| {
                meta.target() != "profile"
            }))
    });

    #[cfg(feature = "tracy")]
    let tracy = Some(tracing_tracy::TracyLayer::default());
    #[cfg(not(feature = "tracy"))]
    let tracy: Option<tracing_subscriber::layer::Identity> = None;

    tracing_subscriber::registry()
        .with(filter)
        .with(tracy)
        .with(console)
        .with(EngineLayer {
            ring,
            start: Instant::now(),
        })
        .try_init()
        .map_err(|_| DiagError::AlreadyInitialized)?;
    if let Some(error) = json_error {
        tracing::warn!(%error, "JSONL 로그 파일을 만들 수 없어 콘솔에만 씁니다");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{LogRecord, LogRing};
    use serde_json::Map;
    use std::collections::VecDeque;
    use std::sync::Mutex;

    fn record(frame: u64) -> LogRecord {
        LogRecord {
            frame,
            elapsed_ms: 0,
            level: "INFO",
            target: "test".into(),
            message: format!("m{frame}"),
            fields: Map::new(),
        }
    }

    #[test]
    fn ring_keeps_only_latest() {
        let ring = LogRing {
            records: Mutex::new(VecDeque::new()),
            capacity: 3,
        };
        for f in 1..=5 {
            ring.push(record(f));
        }
        let frames: Vec<u64> = ring.recent(10).iter().map(|r| r.frame).collect();
        assert_eq!(frames, vec![3, 4, 5]);
        let last_two: Vec<u64> = ring.recent(2).iter().map(|r| r.frame).collect();
        assert_eq!(last_two, vec![4, 5]);
    }

    #[test]
    fn record_serializes_as_one_json_line() {
        let line = serde_json::to_string(&record(7)).unwrap();
        assert_eq!(
            line,
            r#"{"frame":7,"elapsed_ms":0,"level":"INFO","target":"test","message":"m7"}"#
        );
    }
}
