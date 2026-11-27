//! 진단 명령: 프레임·시스템 통계, 메모리, 프로파일 캡처 (설계 §4.16).

use std::path::PathBuf;

use engine_app::{FrameStats, JobSettings, ProfileCapture, ScheduleInfo, Stage, SystemStats};
use engine_ecs::World;
use engine_reflect::Reflect;
use serde_json::{Value as Json, json};

use crate::{Access, Command, CommandBarrier, CommandContext, CommandError, codes};

#[expect(
    clippy::cast_precision_loss,
    reason = "표시용 변환: 2^52(ns면 약 52일)를 넘을 때만 정밀도가 줄어든다"
)]
fn to_f64(value: u64) -> f64 {
    value as f64
}

/// ns → ms (소수 셋째 자리 = μs 단위).
fn ms(ns: u64) -> f64 {
    to_f64(ns / 1_000) / 1_000.0
}

/// ns → μs.
fn us(ns: u64) -> f64 {
    to_f64(ns) / 1_000.0
}

/// 바이트 → MiB (소수 둘째 자리).
fn mib(bytes: u64) -> f64 {
    (to_f64(bytes) / 1_048_576.0 * 100.0).round() / 100.0
}

fn stage_label(stage: Stage) -> &'static str {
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

/// 프레임 시간 통계 (UE `stat unit`): 마지막 프레임과 최근 120프레임의 평균·최대 CPU 시간, FPS, 스테이지별 시간.
///
/// CPU 시간은 엔진이 일한 시간이다 — 수직 동기화로 기다린 시간(`vsync_wait_ms`)은 빠져 있다.
#[derive(Reflect, Default)]
pub struct StatsFrame;

impl Command for StatsFrame {
    const NAME: &'static str = "stats.frame";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let stats = ctx
            .world
            .resource::<FrameStats>()
            .ok_or_else(|| CommandError::internal("FrameStats 리소스가 없습니다"))?;
        let mut stages = serde_json::Map::new();
        for stage in Stage::ALL {
            let ns = stats.stage_ns[stage as usize];
            if ns > 0 {
                stages.insert(stage_label(stage).to_owned(), json!(ms(ns)));
            }
        }
        Ok(json!({
            "last_frame": stats.frame,
            "cpu_ms": ms(stats.cpu_ns),
            "avg_cpu_ms": ms(stats.avg_cpu_ns()),
            "max_cpu_ms": ms(stats.max_cpu_ns()),
            "fps": (stats.fps() * 10.0).round() / 10.0,
            "samples": stats.samples(),
            "fixed_steps": stats.fixed_steps,
            "stages_ms": stages,
            "allocations": stats.allocations,
            "gpu_ms": stats.gpu_ns.map(ms),
            "vsync_wait_ms": ms(stats.present_wait_ns),
            "render_thread_ms": stats.render_thread_ns.map(ms),
            "rendered_frame": stats.rendered_frame,
            "note": if stats.render_thread_ns.is_some() {
                "렌더 스레드 켬: cpu = 메인 스레드가 일한 시간 (렌더 스레드를 기다린 시간 vsync_wait_ms 제외), render_thread_ms = 렌더 스레드가 rendered_frame을 그린 시간"
            } else {
                "cpu = 엔진이 일한 시간 (vsync 대기 제외), fps = 벽시계 기준"
            },
        }))
    }
}

/// 시스템별 실행 시간, 평균이 큰 순서 (UE `stat game`의 틱 함수별 시간).
#[derive(Reflect, Default)]
pub struct StatsSystems {
    /// 상위 몇 개 (기본 20)
    top: Option<u32>,
}

impl Command for StatsSystems {
    const NAME: &'static str = "stats.systems";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let stats = ctx
            .world
            .resource::<SystemStats>()
            .ok_or_else(|| CommandError::internal("SystemStats 리소스가 없습니다"))?;
        let mut systems: Vec<_> = stats.systems.iter().filter(|s| s.runs > 0).collect();
        systems.sort_by_key(|s| std::cmp::Reverse(s.avg_ns));
        let top = self.top.unwrap_or(20) as usize;
        let rows: Vec<Json> = systems
            .iter()
            .take(top)
            .map(|s| {
                json!({
                    "name": s.name,
                    "stage": stage_label(s.stage),
                    "avg_us": us(s.avg_ns),
                    "last_us": us(s.last_ns),
                    "max_us": us(s.max_ns),
                    "runs": s.runs,
                    "batch": s.batch,
                    "thread": thread_label(s.thread),
                })
            })
            .collect();
        Ok(json!({ "count": systems.len(), "systems": rows }))
    }
}

fn thread_label(thread: u32) -> String {
    match thread {
        0 => "main".to_owned(),
        n => format!("worker-{}", n - 1),
    }
}

/// 병렬 스케줄 (M12 잡 시스템): 스테이지마다 함께 실행되는 시스템 묶음(배치)과, 앞 배치와 나뉜 이유.
///
/// 같은 배치의 시스템은 워커 스레드에서 동시에 돈다. 나뉜 이유는 접근이 겹치는 컴포넌트·리소스
/// (예: "`Velocity` (이쪽이 읽고 저쪽이 씀) — `steer`와 겹침"), 독점 시스템, 지연 명령(`Commands`) 중 하나다.
/// 병렬로 돌게 하려면 겹치는 접근을 없애거나 쿼리에 `Without<..>`를 붙여 배타적으로 만든다.
#[derive(Reflect, Default)]
pub struct StatsSchedule {
    /// 이 스테이지만 (예: "Update"). 없으면 전부
    stage: Option<String>,
}

impl Command for StatsSchedule {
    const NAME: &'static str = "stats.schedule";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let info = ctx
            .world
            .resource::<ScheduleInfo>()
            .ok_or_else(|| CommandError::internal("ScheduleInfo 리소스가 없습니다"))?;
        let timings = ctx.world.resource::<SystemStats>();
        let timing = |stage: Stage, name: &str| {
            timings.and_then(|t| {
                t.systems
                    .iter()
                    .find(|s| s.stage == stage && s.name == name)
            })
        };
        let mut stages = Vec::new();
        let mut batch_count = 0;
        let mut parallel = 0;
        for stage in &info.stages {
            let label = stage_label(stage.stage);
            if self
                .stage
                .as_deref()
                .is_some_and(|s| !s.eq_ignore_ascii_case(label))
            {
                continue;
            }
            let batches: Vec<Json> = stage
                .batches
                .iter()
                .map(|batch| {
                    batch_count += 1;
                    if batch.systems.len() > 1 {
                        parallel += 1;
                    }
                    let systems: Vec<Json> = batch
                        .systems
                        .iter()
                        .map(|name| {
                            let t = timing(stage.stage, name);
                            json!({
                                "name": name,
                                "last_us": t.map(|t| us(t.last_ns)),
                                "thread": t.map(|t| thread_label(t.thread)),
                            })
                        })
                        .collect();
                    json!({ "systems": systems, "split_reason": batch.reason })
                })
                .collect();
            stages.push(json!({ "stage": label, "batches": batches }));
        }
        Ok(json!({
            "threads": info.threads,
            "pool": engine_platform::jobs::pool_size(),
            "batches": batch_count,
            "parallel_batches": parallel,
            "stages": stages,
            "note": "같은 배치 = 동시에 실행될 수 있음. threads 1이면 모두 메인 스레드에서 차례로",
        }))
    }
}

/// 잡 시스템 스레드 수를 바꾼다 (UE `-onethread`를 실행 중에). 다음 프레임부터 적용.
///
/// 1이면 모든 시스템이 메인 스레드에서 차례로 (병렬 버그를 의심할 때), 0이면 코어 수.
/// 인자 없이 부르면 지금 값만 돌려준다. 결과는 스레드 수와 상관없이 같다.
#[derive(Reflect, Default)]
pub struct JobsThreads {
    /// 새 스레드 수 (0 = 코어 수, 1 = 순차)
    threads: Option<u32>,
}

impl Command for JobsThreads {
    const NAME: &'static str = "jobs.threads";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let settings = ctx
            .world
            .resource_mut::<JobSettings>()
            .ok_or_else(|| CommandError::internal("JobSettings 리소스가 없습니다"))?;
        let before = settings.threads;
        if let Some(threads) = self.threads {
            settings.threads = if threads == 0 {
                engine_platform::jobs::available()
            } else {
                threads as usize
            };
        }
        Ok(json!({
            "before": before,
            "threads": settings.threads,
            "cores": engine_platform::jobs::available(),
            "applies": "다음 프레임부터",
        }))
    }
}

/// 힙 메모리 통계 (UE `stat memory`). `--features profiling` 빌드에서만 집계된다.
#[derive(Reflect, Default)]
pub struct StatsMemory;

impl Command for StatsMemory {
    const NAME: &'static str = "stats.memory";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let Some(stats) = engine_platform::alloc::stats() else {
            return Err(CommandError::new(
                codes::UNSUPPORTED,
                "이 빌드에는 할당 집계가 없습니다",
            )
            .hint("`--features profiling`으로 빌드하세요 (예: cargo run -p hello --features profiling)"));
        };
        let frame_allocations = ctx
            .world
            .resource::<FrameStats>()
            .and_then(|s| s.allocations);
        Ok(json!({
            "live_mib": mib(stats.live_bytes),
            "peak_mib": mib(stats.peak_bytes),
            "allocations": stats.allocations,
            "deallocations": stats.deallocations,
            "last_frame_allocations": frame_allocations,
        }))
    }
}

/// N프레임 동안 프레임·스테이지·시스템 구간을 기록해 Chrome Trace JSON으로 저장한다 (UE Insights 캡처).
///
/// 결과 파일은 <https://ui.perfetto.dev> 나 `chrome://tracing`에 끌어다 놓으면 타임라인으로 보인다.
/// 캡처가 끝날 때까지 다음 명령은 기다린다.
#[derive(Reflect, Default)]
pub struct ProfileCaptureCommand {
    /// 기록할 프레임 수 (기본 60, 최대 3600)
    frames: Option<u32>,
    /// 저장 경로 (기본 `saved/profiles/capture-<유닉스ms>.json`)
    path: Option<String>,
}

impl Command for ProfileCaptureCommand {
    const NAME: &'static str = "profile.capture";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        if ctx.world.contains_resource::<ProfileCapture>() {
            return Err(
                CommandError::new(codes::BUSY, "다른 프로파일 캡처가 진행 중입니다")
                    .hint("끝난 뒤 다시 요청하세요"),
            );
        }
        let frames = self.frames.unwrap_or(60).clamp(1, 3_600);
        let path = self.path.map_or_else(
            || {
                PathBuf::from(format!(
                    "saved/profiles/capture-{}.json",
                    engine_platform::clock::unix_millis()
                ))
            },
            PathBuf::from,
        );
        let frame = ctx.frame();
        let last = frame + u64::from(frames) - 1;
        ctx.world
            .insert_resource(ProfileCapture::new(frames, path.clone()));
        ctx.world
            .insert_resource(CommandBarrier { until_frame: last });
        Ok(json!({
            "path": path.display().to_string(),
            "frames": frames,
            "first_frame": frame,
            "last_frame": last,
            "open_with": "https://ui.perfetto.dev (파일을 끌어다 놓기)",
            "note": format!("다음 명령은 캡처가 끝나 파일이 써진 뒤(프레임 {}) 실행됩니다", last + 1),
        }))
    }
}

/// 다 모인 캡처를 파일로 쓴다. `Stage::Commands`에서 명령 처리보다 먼저 돈다.
pub(crate) fn finish_profile_capture(world: &mut World) {
    if !world
        .resource::<ProfileCapture>()
        .is_some_and(ProfileCapture::is_done)
    {
        return;
    }
    let Some(capture) = world.remove_resource::<ProfileCapture>() else {
        return;
    };
    let text = capture.to_chrome_json();
    match engine_platform::fs::write_output_file(&capture.path, text.as_bytes()) {
        Ok(()) => tracing::info!(
            target: "profile",
            path = %capture.path.display(),
            frames = capture.frames_captured,
            events = capture.events.len(),
            "프로파일 캡처 저장 (https://ui.perfetto.dev 에서 열기)"
        ),
        Err(error) => tracing::error!(
            target: "profile",
            path = %capture.path.display(),
            %error,
            "프로파일 캡처를 쓸 수 없습니다"
        ),
    }
}
