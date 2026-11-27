//! 프레임 통계와 프로파일 캡처 — 게임 루프가 직접 잰다 (시스템 코드에는 아무것도 적지 않는다).
//!
//! | UE | rustengine | 읽는 곳 |
//! |---|---|---|
//! | `stat unit` | [`FrameStats`] 리소스: 프레임·스테이지 CPU 시간, 고정 틱 횟수, 최근 120프레임 평균·최대 | `stats.frame` 명령 |
//! | `stat game` (틱 함수별) | [`SystemStats`] 리소스: 시스템별 최근·평균·최대 시간 | `stats.systems` 명령 |
//! | Insights `.utrace` | [`ProfileCapture`]: N프레임의 프레임·스테이지·시스템 구간 → Chrome Trace JSON | `profile.capture` 명령 → Perfetto·`chrome://tracing`에서 열기 |
//!
//! 측정 비용: 시스템이 있는 스테이지마다 `Instant::now()` (시스템 수 + 1)회. 빈 스테이지는 재지 않는다.

use std::fmt::Write as _;
use std::path::PathBuf;
use std::time::Instant;

use crate::Stage;

/// 평균·최대를 구할 최근 프레임 수.
pub const HISTORY: usize = 120;

/// 매 프레임 갱신되는 프레임 통계 리소스.
#[derive(Debug, Clone)]
pub struct FrameStats {
    /// 마지막으로 끝난 프레임 번호.
    pub frame: u64,
    /// 그 프레임의 CPU 시간 (`App::update` 전체, ns).
    pub cpu_ns: u64,
    /// 스테이지별 CPU 시간 (ns, [`Stage::ALL`] 순서). `FixedUpdate`는 여러 번 돈 합계.
    pub stage_ns: [u64; 8],
    /// 그 프레임에서 `FixedUpdate`가 돈 횟수.
    pub fixed_steps: u32,
    /// 이전 프레임 시작 → 이번 프레임 시작 벽시계 시간 (ns). vsync·대기 포함, FPS의 기준.
    pub wall_ns: u64,
    /// 그 프레임의 힙 할당 횟수 (`profiling` 빌드만, 아니면 `None`).
    pub allocations: Option<u64>,
    /// 화면 표시(수직 동기화)를 기다린 시간 (ns). `cpu_ns`에 포함돼 있다 — 실제 작업 시간은 `cpu_ns - present_wait_ns`.
    pub present_wait_ns: u64,
    /// GPU가 그리는 데 걸린 시간 (ns). 렌더러가 타임스탬프를 지원할 때만, 몇 프레임 늦게 도착한 값.
    pub gpu_ns: Option<u64>,
    /// 렌더 스레드가 켜져 있을 때: 앞 프레임을 그리는 데 렌더 스레드가 쓴 시간 (ns, 화면 표시 대기 포함).
    /// 이때 `present_wait_ns`는 메인 스레드가 렌더 스레드를 기다린 시간이다.
    pub render_thread_ns: Option<u64>,
    /// 렌더 스레드가 마지막으로 다 그린 게임 프레임 번호 (켜져 있으면 `frame - 1`쯤).
    pub rendered_frame: Option<u64>,
    /// 렌더 스레드 안에서 화면 표시(수직 동기화)를 기다린 시간 (ns).
    pub render_present_wait_ns: u64,
    cpu_history: [u64; HISTORY],
    wall_history: [u64; HISTORY],
    len: usize,
    head: usize,
}

impl Default for FrameStats {
    fn default() -> Self {
        Self {
            frame: 0,
            cpu_ns: 0,
            stage_ns: [0; 8],
            fixed_steps: 0,
            wall_ns: 0,
            allocations: None,
            gpu_ns: None,
            render_thread_ns: None,
            rendered_frame: None,
            render_present_wait_ns: 0,
            present_wait_ns: 0,
            cpu_history: [0; HISTORY],
            wall_history: [0; HISTORY],
            len: 0,
            head: 0,
        }
    }
}

impl FrameStats {
    pub(crate) fn push(&mut self, cpu_ns: u64, wall_ns: u64) {
        self.cpu_ns = cpu_ns;
        self.wall_ns = wall_ns;
        self.cpu_history[self.head] = cpu_ns;
        self.wall_history[self.head] = wall_ns;
        self.head = (self.head + 1) % HISTORY;
        self.len = (self.len + 1).min(HISTORY);
    }

    fn recent(history: &[u64; HISTORY], len: usize) -> &[u64] {
        &history[..len]
    }

    /// 평균에 쓴 프레임 수 (최대 [`HISTORY`]).
    #[must_use]
    pub fn samples(&self) -> usize {
        self.len
    }

    /// 최근 프레임의 평균 CPU 시간 (ns).
    #[must_use]
    pub fn avg_cpu_ns(&self) -> u64 {
        average(Self::recent(&self.cpu_history, self.len))
    }

    /// 최근 프레임의 최대 CPU 시간 (ns). 스파이크(히치) 찾기용.
    #[must_use]
    pub fn max_cpu_ns(&self) -> u64 {
        Self::recent(&self.cpu_history, self.len)
            .iter()
            .copied()
            .max()
            .unwrap_or(0)
    }

    /// 최근 프레임의 평균 벽시계 간격 (ns).
    #[must_use]
    pub fn avg_wall_ns(&self) -> u64 {
        // 첫 프레임은 이전 프레임이 없어 0이므로 뺀다.
        let recent: Vec<u64> = Self::recent(&self.wall_history, self.len)
            .iter()
            .copied()
            .filter(|&w| w > 0)
            .collect();
        average(&recent)
    }

    /// 최근 프레임 기준 초당 프레임 수.
    #[must_use]
    pub fn fps(&self) -> f64 {
        match self.avg_wall_ns() {
            0 => 0.0,
            ns => 1e9 / ns_f64(ns),
        }
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "ns 값이 2^52(약 52일)를 넘을 때만 정밀도가 줄어든다 — 표시용으로 충분"
)]
fn ns_f64(ns: u64) -> f64 {
    ns as f64
}

fn average(values: &[u64]) -> u64 {
    if values.is_empty() {
        0
    } else {
        values.iter().sum::<u64>() / values.len() as u64
    }
}

/// 시스템 하나의 실행 시간.
#[derive(Debug, Clone)]
pub struct SystemTiming {
    /// 스테이지.
    pub stage: Stage,
    /// 시스템 이름 (Rust 경로, 예: `scene_demo::poison`).
    pub name: &'static str,
    /// 마지막 실행 시간 (ns).
    pub last_ns: u64,
    /// 이동 평균 (ns, 최근 실행에 가중치 1/16).
    pub avg_ns: u64,
    /// 시작 후 최대 (ns).
    pub max_ns: u64,
    /// 실행 횟수.
    pub runs: u64,
    /// 핫패치로 본문을 바꿀 수 있는지 (캡처 있는 클로저 시스템은 false).
    pub hot_patchable: bool,
    /// 스테이지 안 배치 번호 (같은 번호끼리 함께 실행될 수 있다, `stats.schedule`).
    pub batch: u32,
    /// 마지막 실행 스레드: 0 = 메인, N = `worker-(N-1)`.
    pub thread: u32,
}

impl SystemTiming {
    pub(crate) fn new(stage: Stage, name: &'static str, hot_patchable: bool) -> Self {
        Self {
            stage,
            name,
            hot_patchable,
            batch: 0,
            thread: 0,
            last_ns: 0,
            avg_ns: 0,
            max_ns: 0,
            runs: 0,
        }
    }

    pub(crate) fn record(&mut self, ns: u64, thread: Option<u32>) {
        self.thread = thread.unwrap_or(0);
        self.last_ns = ns;
        self.max_ns = self.max_ns.max(ns);
        self.avg_ns = if self.runs == 0 {
            ns
        } else {
            self.avg_ns - self.avg_ns / 16 + ns / 16
        };
        self.runs += 1;
    }
}

/// 병렬 스케줄 리소스: 스테이지마다 배치 구성과 나뉜 이유 (`stats.schedule`). 시스템이 추가되면 갱신된다.
#[derive(Debug, Clone, Default)]
pub struct ScheduleInfo {
    /// 병렬 실행에 쓰는 스레드 수 (1이면 순차).
    pub threads: usize,
    /// 스테이지별 배치 (시스템이 있는 스테이지만).
    pub stages: Vec<StageBatches>,
}

/// 한 스테이지의 배치들.
#[derive(Debug, Clone)]
pub struct StageBatches {
    /// 스테이지.
    pub stage: Stage,
    /// 실행 순서대로의 배치.
    pub batches: Vec<BatchInfo>,
}

/// 배치 하나.
#[derive(Debug, Clone)]
pub struct BatchInfo {
    /// 함께 실행되는 시스템 (등록 순서).
    pub systems: Vec<&'static str>,
    /// 앞 배치와 나뉜 이유 (첫 배치는 `None`). 예: "`Velocity` (이쪽이 읽고 저쪽이 씀) — `steer`와 겹침".
    pub reason: Option<String>,
}

/// 시스템별 실행 시간 리소스 (스테이지 순서, 스테이지 안에서는 실행 순서).
#[derive(Debug, Clone, Default)]
pub struct SystemStats {
    /// 시스템 목록.
    pub systems: Vec<SystemTiming>,
}

/// 구간 하나 (Chrome Trace의 "complete event").
#[derive(Debug, Clone)]
pub struct TraceEvent {
    /// 구간 이름 (시스템 경로, 스테이지 이름, `frame`).
    pub name: &'static str,
    /// 분류: `frame` / `stage` / `system`.
    pub category: &'static str,
    /// 캡처 시작부터 구간 시작까지 (ns).
    pub start_ns: u64,
    /// 구간 길이 (ns).
    pub duration_ns: u64,
    /// 프레임 번호.
    pub frame: u64,
    /// 실행 스레드: 0 = 메인, N = `worker-(N-1)`.
    pub thread: u32,
}

/// 렌더 스레드(M13) 구간의 트랙 번호 (`TraceEvent::thread`). 캡처에서 `render` 줄로 보인다.
pub const RENDER_THREAD: u32 = 998;

/// 진행 중인 프로파일 캡처 리소스. 넣으면 게임 루프가 다음 프레임부터 구간을 모은다.
/// `profile.capture` 명령이 넣고, 다 모이면 파일로 쓰고 지운다.
#[derive(Debug)]
pub struct ProfileCapture {
    /// 남은 프레임 수.
    pub frames_left: u32,
    /// 모은 프레임 수.
    pub frames_captured: u32,
    /// 결과를 쓸 경로.
    pub path: PathBuf,
    /// 모은 구간.
    pub events: Vec<TraceEvent>,
    pub(crate) origin: Instant,
}

impl ProfileCapture {
    /// `frames`프레임을 모아 `path`에 쓸 캡처.
    #[must_use]
    pub fn new(frames: u32, path: PathBuf) -> Self {
        Self {
            frames_left: frames,
            frames_captured: 0,
            path,
            events: Vec::new(),
            origin: Instant::now(),
        }
    }

    /// 게임 루프 밖(렌더 스레드 등)에서 잰 구간을 더한다.
    pub fn push_span(
        &mut self,
        category: &'static str,
        name: &'static str,
        start: Instant,
        end: Instant,
        thread: u32,
        frame: u64,
    ) {
        self.events.push(TraceEvent {
            name,
            category,
            start_ns: nanos(start.saturating_duration_since(self.origin)),
            duration_ns: nanos(end.saturating_duration_since(start)),
            frame,
            thread,
        });
    }

    /// 다 모였는지.
    #[must_use]
    pub fn is_done(&self) -> bool {
        self.frames_left == 0
    }

    /// Chrome Trace Event 형식 JSON. <https://ui.perfetto.dev> 또는 `chrome://tracing`에서 연다.
    #[must_use]
    pub fn to_chrome_json(&self) -> String {
        let mut out = String::with_capacity(self.events.len() * 120 + 128);
        out.push_str("{\"displayTimeUnit\":\"ms\",\"traceEvents\":[\n");
        out.push_str(
            "{\"name\":\"thread_name\",\"ph\":\"M\",\"pid\":1,\"tid\":1,\"args\":{\"name\":\"main (game)\"}}",
        );
        let mut workers: Vec<u32> = self
            .events
            .iter()
            .map(|e| e.thread)
            .filter(|&t| t > 0 && t != RENDER_THREAD)
            .collect();
        if self.events.iter().any(|e| e.thread == RENDER_THREAD) {
            let _ = write!(
                out,
                ",
{{\"name\":\"thread_name\",\"ph\":\"M\",\"pid\":1,\"tid\":{},\"args\":{{\"name\":\"render\"}}}}",
                RENDER_THREAD + 1
            );
        }
        workers.sort_unstable();
        workers.dedup();
        for worker in workers {
            let _ = write!(
                out,
                ",\n{{\"name\":\"thread_name\",\"ph\":\"M\",\"pid\":1,\"tid\":{},\"args\":{{\"name\":\"worker-{}\"}}}}",
                worker + 1,
                worker - 1
            );
        }
        for event in &self.events {
            let _ = write!(
                out,
                ",\n{{\"name\":\"{}\",\"cat\":\"{}\",\"ph\":\"X\",\"ts\":{:.3},\"dur\":{:.3},\"pid\":1,\"tid\":{},\"args\":{{\"frame\":{}}}}}",
                escape(event.name),
                event.category,
                ns_f64(event.start_ns) / 1000.0,
                ns_f64(event.duration_ns) / 1000.0,
                event.thread + 1,
                event.frame
            );
        }
        out.push_str("\n]}\n");
        out
    }
}

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

/// 이번 프레임의 측정 상태 (App 안에서만 쓴다).
pub(crate) struct Recorder {
    /// 캡처 중이면 기준 시각.
    pub capture_origin: Option<Instant>,
    pub frame: u64,
    pub events: Vec<TraceEvent>,
    pub stage_ns: [u64; 8],
    pub fixed_steps: u32,
    /// 워커 스레드에서 일어난 힙 할당 (메인 스레드 집계에 더한다).
    pub worker_allocations: u64,
}

impl Recorder {
    pub fn new() -> Self {
        Self {
            capture_origin: None,
            frame: 0,
            events: Vec::new(),
            stage_ns: [0; 8],
            fixed_steps: 0,
            worker_allocations: 0,
        }
    }

    pub fn begin(&mut self, frame: u64) {
        self.frame = frame;
        self.capture_origin = None;
        self.events.clear();
        self.stage_ns = [0; 8];
        self.fixed_steps = 0;
        self.worker_allocations = 0;
    }

    pub fn span(
        &mut self,
        category: &'static str,
        name: &'static str,
        start: Instant,
        end: Instant,
        thread: u32,
    ) {
        if let Some(origin) = self.capture_origin {
            self.events.push(TraceEvent {
                name,
                category,
                start_ns: nanos(start.saturating_duration_since(origin)),
                duration_ns: nanos(end - start),
                frame: self.frame,
                thread,
            });
        }
    }
}

/// `Duration` → ns (u64로 584년까지).
pub(crate) fn nanos(duration: std::time::Duration) -> u64 {
    u64::try_from(duration.as_nanos()).unwrap_or(u64::MAX)
}

/// 스테이지 이름 (트레이스 표시용).
pub(crate) fn stage_name(stage: Stage) -> &'static str {
    match stage {
        Stage::Commands => "Commands",
        Stage::First => "First",
        Stage::FixedUpdate => "FixedUpdate",
        Stage::Update => "Update",
        Stage::PostUpdate => "PostUpdate",
        Stage::Extract => "Extract",
        Stage::Render => "Render",
        Stage::Last => "Last",
    }
}
