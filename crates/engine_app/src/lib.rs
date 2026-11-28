//! App, Plugin, 스테이지, 게임 루프.
//!
//! UE 대응: `UGameEngine::Tick` + 모듈(`IModuleInterface`) + 틱 그룹(`ETickingGroup`).
//!
//! ```text
//! 매 프레임 (App::update):
//!   프레임 번호 증가
//!   Startup     (첫 프레임에 한 번)
//!   Commands    (원격·저널 명령 실행 — 일시정지·단계 진행이 이번 프레임부터 적용되도록 시간 갱신 전)
//!   Time 갱신   (일시정지·배속·단계 진행 반영)
//!   First
//!   FixedUpdate (누적 시간만큼 0~N회, 기본 60Hz)
//!   Update
//!   PostUpdate
//!   Extract     (게임 월드 → 렌더 월드, M3부터 사용)
//!   Render
//!   Last        (진단 통계)
//! ```
//! 시스템은 매개변수 함수(`fn(Res<Time>, Query<..>)`)이거나 독점 함수(`fn(&mut World)`)다.

mod args;
mod rng;
mod schedule;
pub mod stats;

use std::any::type_name;
use std::time::{Duration, Instant};

pub use args::{AppArgs, ArgsError};
use engine_diag::engine_check_no_entry;
use engine_ecs::{IntoSystem, Resource, World};
use engine_time::Time;
pub use rng::Rng;
use schedule::{StageSchedule, SystemEntry};
pub use stats::{
    BatchInfo, FrameStats, ProfileCapture, ScheduleInfo, StageBatches, SystemStats, SystemTiming,
    TraceEvent,
};
use stats::{Recorder, nanos, stage_name};

/// 프레임 안의 실행 단계. 선언 순서대로 실행된다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Stage {
    /// 프레임 맨 앞, 게임 시간 갱신 전: 명령 처리 전용 (`engine_command`). 게임 코드는 쓰지 않는다.
    Commands,
    /// 프레임 시작: 입력·시간 같은 기반 상태 갱신.
    First,
    /// 고정 간격 시뮬레이션 (게임플레이·물리·네트워크). 프레임당 0~N회.
    FixedUpdate,
    /// 일반 게임 로직.
    Update,
    /// 후처리: 트랜스폼 전파 등.
    PostUpdate,
    /// 렌더 월드로 데이터 복사.
    Extract,
    /// GPU 명령 제출.
    Render,
    /// 프레임 끝: 진단 통계.
    Last,
}

impl Stage {
    /// 실행 순서대로 나열한 모든 스테이지.
    pub const ALL: [Self; 8] = [
        Self::Commands,
        Self::First,
        Self::FixedUpdate,
        Self::Update,
        Self::PostUpdate,
        Self::Extract,
        Self::Render,
        Self::Last,
    ];

    fn index(self) -> usize {
        match self {
            Self::Commands => 0,
            Self::First => 1,
            Self::FixedUpdate => 2,
            Self::Update => 3,
            Self::PostUpdate => 4,
            Self::Extract => 5,
            Self::Render => 6,
            Self::Last => 7,
        }
    }
}

/// 앱 종료 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppExit {
    /// 정상 종료.
    Success,
    /// 오류 종료 (프로세스 종료 코드).
    Error(u8),
}

impl AppExit {
    /// 프로세스 종료 코드.
    #[must_use]
    pub fn code(self) -> i32 {
        match self {
            Self::Success => 0,
            Self::Error(code) => i32::from(code.max(1)),
        }
    }
}

/// 종료 요청 리소스. 시스템이 [`request_exit`]로 넣으면 그 프레임이 끝난 뒤 종료한다.
#[derive(Debug, Clone, Copy)]
pub struct ExitRequest(pub AppExit);

/// 이번 프레임이 끝나면 앱을 종료하도록 요청한다.
pub fn request_exit(world: &mut World, exit: AppExit) {
    world.insert_resource(ExitRequest(exit));
}

/// 기능 단위 묶음. 리소스·시스템을 App에 등록한다.
/// UE 대응: 모듈/플러그인의 `StartupModule`.
pub trait Plugin {
    /// App에 기능을 등록한다.
    fn build(&self, app: &mut App);

    /// 로그·중복 검사에 쓰는 이름. 기본은 타입 이름.
    fn name(&self) -> &str {
        type_name::<Self>()
    }
}

/// 시간 진행 방식.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClockMode {
    /// 실제 벽시계 (창 모드 기본).
    Real,
    /// 매 프레임 고정 시간만큼 진행 (헤드리스 기본). 실행 속도와 무관하게 결과가 같다 (설계 P9).
    Fixed(Duration),
}

/// 이번 프레임의 실제 경과 시간 리소스 (게임 루프가 매 프레임 갱신). 세션 녹화·재생이 쓴다.
///
/// - `real_delta`: 일시정지·배속을 적용하기 **전**의 경과 시간 (창 모드는 벽시계, 헤드리스는 고정 1/60초)
/// - `replace_delta`: `Stage::Commands`에서 넣으면 이번 프레임은 그 값으로 진행 (저널 재생이 녹화된 시간을 넣는다)
#[derive(Debug, Clone, Copy, Default)]
pub struct FrameClock {
    /// 시간 진행 방식.
    pub real: bool,
    /// 이번 프레임에 적용된 실제 경과 시간.
    pub real_delta: Duration,
    /// 이번 프레임에 대신 쓸 경과 시간 (한 번 쓰고 비운다).
    pub replace_delta: Option<Duration>,
}

type Runner = Box<dyn FnOnce(App) -> AppExit>;

/// 잡 시스템 설정 리소스. `threads`를 바꾸면 다음 프레임부터 적용된다 (0 = 코어 수, 1 = 순차).
/// 명령 `jobs.threads`, 명령줄 `--threads`와 같은 값.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JobSettings {
    /// 병렬 실행 스레드 수 (적용된 뒤에는 0 대신 실제 수).
    pub threads: usize,
}

/// 엔진 애플리케이션. 월드·스케줄·러너를 소유한다.
pub struct App {
    world: World,
    startup: Vec<SystemEntry>,
    stages: [StageSchedule; 8],
    plugins: Vec<String>,
    runner: Option<Runner>,
    clock: ClockMode,
    last_instant: Option<Instant>,
    frame_limit: Option<u64>,
    pacing: Option<Duration>,
    recorder: Recorder,
    last_frame_start: Option<Instant>,
    threads: usize,
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

impl App {
    /// 빈 앱. `Time` 리소스만 들어 있다.
    #[must_use]
    pub fn new() -> Self {
        let mut world = World::new();
        world.insert_resource(Time::default());
        world.insert_resource(FrameStats::default());
        world.insert_resource(SystemStats::default());
        world.insert_resource(ScheduleInfo::default());
        world.insert_resource(JobSettings {
            threads: engine_platform::jobs::threads(),
        });
        world.insert_resource(FrameClock {
            real: true,
            ..FrameClock::default()
        });
        Self {
            world,
            startup: Vec::new(),
            stages: std::array::from_fn(|_| StageSchedule::default()),
            plugins: Vec::new(),
            runner: None,
            clock: ClockMode::Real,
            last_instant: None,
            frame_limit: None,
            pacing: None,
            recorder: Recorder::new(),
            last_frame_start: None,
            threads: engine_platform::jobs::threads(),
        }
    }

    /// 플러그인을 등록한다. 같은 이름의 플러그인을 두 번 넣으면 경고 후 무시한다.
    #[expect(
        clippy::needless_pass_by_value,
        reason = "등록한 플러그인은 App 소유라는 API 의미를 유지 (bevy와 같은 모양)"
    )]
    pub fn add_plugins<P: Plugin>(&mut self, plugin: P) -> &mut Self {
        let name = plugin.name().to_owned();
        if self.plugins.contains(&name) {
            tracing::warn!(plugin = %name, "플러그인 중복 등록을 무시합니다");
            return self;
        }
        tracing::debug!(plugin = %name, "플러그인 등록");
        self.plugins.push(name);
        plugin.build(self);
        self
    }

    /// 스테이지에 시스템을 추가한다. 같은 스테이지 안에서는 추가한 순서대로 실행된다
    /// (접근이 겹치지 않는 이웃 시스템끼리는 워커 스레드에서 동시에 — 결과는 순서대로 돈 것과 같다).
    ///
    /// 시스템은 두 모양 중 하나다:
    /// - 매개변수 함수 (권장): `fn movement(time: Res<Time>, mut q: Query<(&mut Pos, &Vel)>)`
    /// - 독점 함수: `fn(&mut World)` — 월드 전체가 필요할 때 (씬 로드 등)
    ///
    /// 매개변수끼리 충돌하면(같은 컴포넌트를 `&mut`와 `&`로) 여기서 바로 실패한다.
    pub fn add_systems<M>(&mut self, stage: Stage, system: impl IntoSystem<M>) -> &mut Self {
        let system = system.into_system(&mut self.world);
        self.stages[stage.index()].push(SystemEntry::new(stage, system));
        self
    }

    /// 첫 프레임 시작 전에 한 번만 실행할 시스템을 추가한다.
    pub fn add_startup_system<M>(&mut self, system: impl IntoSystem<M>) -> &mut Self {
        let system = system.into_system(&mut self.world);
        self.startup.push(SystemEntry::new(Stage::First, system));
        self
    }

    /// 리소스를 넣는다.
    pub fn insert_resource<R: Resource>(&mut self, value: R) -> &mut Self {
        self.world.insert_resource(value);
        self
    }

    /// 월드를 읽기 전용으로 빌린다.
    #[must_use]
    pub fn world(&self) -> &World {
        &self.world
    }

    /// 월드를 수정 가능하게 빌린다.
    pub fn world_mut(&mut self) -> &mut World {
        &mut self.world
    }

    /// 러너(메인 루프를 도는 함수)를 지정한다. 창 플러그인이 winit 루프로 교체한다.
    pub fn set_runner<F: FnOnce(Self) -> AppExit + 'static>(&mut self, runner: F) -> &mut Self {
        self.runner = Some(Box::new(runner));
        self
    }

    /// 시간 진행 방식을 지정한다.
    pub fn set_clock(&mut self, clock: ClockMode) -> &mut Self {
        self.clock = clock;
        if let Some(info) = self.world.resource_mut::<FrameClock>() {
            info.real = clock == ClockMode::Real;
        }
        self
    }

    /// 병렬 시스템 실행 스레드 수를 정한다 (`--threads`). 0 = 코어 수, 1 = 한 스레드에서 차례로.
    /// 정해진 값을 돌려준다. 쿼리 병렬 순회(`par_for_each_mut`)도 같은 값을 따른다 (프로세스 전역).
    pub fn set_threads(&mut self, threads: usize) -> usize {
        self.threads = engine_platform::jobs::set_threads(threads);
        self.dirty_schedule_info();
        if let Some(settings) = self.world.resource_mut::<JobSettings>() {
            settings.threads = self.threads;
        }
        self.threads
    }

    /// 병렬 시스템 실행 스레드 수 (1이면 순차).
    #[must_use]
    pub fn threads(&self) -> usize {
        self.threads
    }

    fn dirty_schedule_info(&mut self) {
        if let Some(info) = self.world.resource_mut::<ScheduleInfo>() {
            info.threads = self.threads;
        }
    }

    /// 헤드리스 루프의 프레임 간격. `None`(기본)이면 쉬지 않고 최대한 빠르게 돈다 (CI·테스트용).
    /// 원격 제어 중에는 실시간 속도로 돌게 해서 CPU를 쉬게 하고, 사람·AI가 따라갈 수 있게 한다.
    pub fn set_headless_pacing(&mut self, pacing: Option<Duration>) -> &mut Self {
        self.pacing = pacing;
        self
    }

    /// N 프레임 후 자동 종료. `None`이면 무제한.
    pub fn set_frame_limit(&mut self, limit: Option<u64>) -> &mut Self {
        self.frame_limit = limit;
        self
    }

    /// 한 프레임을 실행한다.
    pub fn update(&mut self) {
        let frame_start = Instant::now();
        let allocations_before = engine_platform::alloc::thread_allocations();
        let mut delta = match self.clock {
            ClockMode::Real => {
                let now = Instant::now();
                let delta = self.last_instant.map_or(Duration::ZERO, |last| now - last);
                self.last_instant = Some(now);
                // µs 단위로 자른다: 저널(`dt`, µs)로 재생할 때 비트 단위로 같은 시간 흐름이 되도록
                Duration::from_micros(u64::try_from(delta.as_micros()).unwrap_or(u64::MAX))
            }
            ClockMode::Fixed(step) => step,
        };
        let frame = self.time_mut().map_or(0, |time| {
            time.begin_frame();
            time.frame()
        });
        engine_diag::set_frame(frame);
        // 게임·명령이 JobSettings를 바꿨으면 이 프레임부터 적용한다.
        let requested = self.world.resource::<JobSettings>().map(|s| s.threads);
        if let Some(requested) = requested
            && requested != self.threads
        {
            self.set_threads(requested);
            tracing::info!(threads = self.threads, "잡 시스템 스레드 수 변경");
        }
        engine_diag::profile_scope!("frame", frame);
        self.recorder.begin(frame);
        // 이미 진행 중인 캡처가 있으면 Commands 스테이지부터 모은다.
        self.recorder.capture_origin = self.active_capture_origin();

        if !self.startup.is_empty() {
            for system in &mut std::mem::take(&mut self.startup) {
                system.run(&mut self.world);
            }
        }
        self.run_stage(Stage::Commands);
        // 캡처는 명령(profile.capture)이 실행된 바로 그 프레임부터 모은다 (그 프레임은 Commands 뒤부터).
        self.recorder.capture_origin = self.active_capture_origin();
        if let Some(clock) = self.world.resource_mut::<FrameClock>() {
            if let Some(replaced) = clock.replace_delta.take() {
                delta = replaced;
            }
            clock.real_delta = delta;
        }
        if let Some(time) = self.time_mut() {
            time.apply_delta(delta);
        }
        for stage in Stage::ALL {
            if stage == Stage::Commands {
                continue;
            }
            if stage == Stage::FixedUpdate {
                while self
                    .world
                    .resource_mut::<Time>()
                    .is_some_and(Time::expend_fixed_step)
                {
                    self.recorder.fixed_steps += 1;
                    self.run_stage(stage);
                }
            } else {
                self.run_stage(stage);
            }
        }
        let allocations = allocations_before
            .zip(engine_platform::alloc::thread_allocations())
            .map(|(before, after)| after - before + self.recorder.worker_allocations);
        self.finish_frame(frame_start, allocations);
    }

    /// 프레임 통계·시스템 통계·캡처를 리소스에 반영한다.
    fn finish_frame(&mut self, frame_start: Instant, allocations: Option<u64>) {
        let end = Instant::now();
        self.recorder.span("frame", "frame", frame_start, end, 0);
        let wall_ns = self
            .last_frame_start
            .map_or(0, |last| nanos(frame_start - last));
        self.last_frame_start = Some(frame_start);
        if let Some(stats) = self.world.resource_mut::<FrameStats>() {
            stats.frame = self.recorder.frame;
            stats.stage_ns = self.recorder.stage_ns;
            stats.fixed_steps = self.recorder.fixed_steps;
            stats.allocations = allocations;
            // 기록은 "일한 시간": 렌더러가 수직 동기화로 기다린 시간은 뺀다 (그래프·평균이 대기로 부풀지 않게).
            let work = nanos(end - frame_start).saturating_sub(stats.present_wait_ns);
            stats.push(work, wall_ns);
        }
        if let Some(stats) = self.world.resource_mut::<SystemStats>() {
            let count: usize = self.stages.iter().map(|s| s.systems.len()).sum();
            let all = || self.stages.iter().flat_map(|s| s.systems.iter());
            if stats.systems.len() == count {
                for (slot, system) in stats.systems.iter_mut().zip(all()) {
                    slot.clone_from(&system.timing);
                }
            } else {
                stats.systems = all().map(|s| s.timing.clone()).collect();
            }
        }
        if self.recorder.capture_origin.is_some()
            && let Some(capture) = self.world.resource_mut::<ProfileCapture>()
        {
            capture.events.append(&mut self.recorder.events);
            capture.frames_left = capture.frames_left.saturating_sub(1);
            capture.frames_captured += 1;
        }
    }

    /// 아직 다 모으지 않은 캡처의 기준 시각.
    fn active_capture_origin(&self) -> Option<Instant> {
        self.world
            .resource::<ProfileCapture>()
            .filter(|c| !c.is_done())
            .map(|c| c.origin)
    }

    fn time_mut(&mut self) -> Option<&mut Time> {
        let time = self.world.resource_mut::<Time>();
        if time.is_none() {
            engine_check_no_entry!("Time 리소스가 사라졌습니다");
        }
        time
    }

    fn run_stage(&mut self, stage: Stage) {
        let schedule = &mut self.stages[stage.index()];
        if schedule.systems.is_empty() {
            return;
        }
        if schedule.plan() {
            self.publish_schedule();
        }
        let schedule = &mut self.stages[stage.index()];
        engine_diag::profile_scope!("stage", ?stage);
        let stage_start = Instant::now();
        let end = schedule.run(
            &mut self.world,
            &mut self.recorder,
            self.threads > 1,
            stage_start,
        );
        self.recorder.stage_ns[stage.index()] += nanos(end - stage_start);
        self.recorder
            .span("stage", stage_name(stage), stage_start, end, 0);
    }

    /// 배치 계획을 `ScheduleInfo` 리소스에 적는다 (`stats.schedule`이 읽는다).
    fn publish_schedule(&mut self) {
        let stages = Stage::ALL
            .iter()
            .zip(&self.stages)
            .filter(|(_, s)| !s.batches.is_empty())
            .map(|(&stage, schedule)| StageBatches {
                stage,
                batches: schedule
                    .batches
                    .iter()
                    .map(|batch| BatchInfo {
                        systems: schedule.systems[batch.range.clone()]
                            .iter()
                            .map(|s| s.name)
                            .collect(),
                        reason: batch.reason.clone(),
                    })
                    .collect(),
            })
            .collect();
        self.world.insert_resource(ScheduleInfo {
            threads: self.threads,
            stages,
        });
    }

    /// 스테이지에 등록된 시스템 이름 (실행 순서대로). 진단 도구·원격 명령(M2)이 쓴다.
    pub fn system_names(&self, stage: Stage) -> impl Iterator<Item = &'static str> + '_ {
        self.stages[stage.index()].systems.iter().map(|s| s.name)
    }

    /// 종료해야 하면 종료 상태를 돌려준다 (종료 요청 또는 프레임 제한 도달).
    #[must_use]
    pub fn exit_status(&self) -> Option<AppExit> {
        if let Some(request) = self.world.resource::<ExitRequest>() {
            return Some(request.0);
        }
        let frame = self.world.resource::<Time>().map_or(0, Time::frame);
        self.frame_limit
            .filter(|&limit| frame >= limit)
            .map(|_| AppExit::Success)
    }

    /// 러너를 실행해 앱이 끝날 때까지 돈다. 러너가 없으면 헤드리스 루프.
    #[must_use = "종료 코드를 프로세스에 돌려줘야 CI·도구가 실패를 알 수 있다"]
    pub fn run(mut self) -> AppExit {
        let runner = self.runner.take().unwrap_or_else(|| Box::new(run_headless));
        let exit = runner(self);
        engine_diag::flush_logs();
        exit
    }
}

/// 헤드리스 러너: 창 없이 종료 조건까지 프레임을 최대한 빠르게 돈다.
/// `--frames`나 종료 요청이 없으면 끝나지 않는다.
pub fn run_headless(mut app: App) -> AppExit {
    tracing::info!(
        clock = ?app.clock,
        frame_limit = ?app.frame_limit,
        pacing = ?app.pacing,
        "헤드리스 루프 시작"
    );
    let mut deadline = Instant::now();
    loop {
        app.update();
        if let Some(exit) = app.exit_status() {
            tracing::info!(?exit, frame = engine_diag::frame(), "종료");
            return exit;
        }
        if let Some(pacing) = app.pacing {
            deadline += pacing;
            let now = Instant::now();
            if deadline > now {
                std::thread::sleep(deadline - now);
            } else if now - deadline > pacing * 8 {
                // 크게 밀렸으면(디버거 정지 등) 따라잡지 말고 지금부터 다시 센다.
                deadline = now;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{App, AppExit, ClockMode, Stage, request_exit};
    use engine_time::Time;

    #[derive(Default)]
    struct Trace(Vec<&'static str>);

    fn push(world: &mut engine_ecs::World, label: &'static str) {
        world.resource_mut::<Trace>().unwrap().0.push(label);
    }

    #[test]
    fn stages_run_in_order_and_fixed_runs_per_step() {
        let mut app = App::new();
        app.insert_resource(Trace::default())
            .set_clock(ClockMode::Fixed(Time::DEFAULT_FIXED_STEP * 2))
            .add_startup_system(|w: &mut engine_ecs::World| push(w, "startup"))
            .add_systems(Stage::Last, |w: &mut engine_ecs::World| push(w, "last"))
            .add_systems(Stage::Update, |w: &mut engine_ecs::World| push(w, "update"))
            .add_systems(Stage::FixedUpdate, |w: &mut engine_ecs::World| {
                push(w, "fixed");
            })
            .add_systems(Stage::First, |w: &mut engine_ecs::World| push(w, "first"));
        app.update();
        assert_eq!(
            app.world().resource::<Trace>().unwrap().0,
            ["startup", "first", "fixed", "fixed", "update", "last"]
        );
        assert_eq!(app.system_names(Stage::Update).count(), 1);
    }

    mod schedule {
        use engine_ecs::{Commands, Component, Query, Res, World};

        use crate::{App, ScheduleInfo, Stage, SystemStats};

        #[derive(Component)]
        struct Pos(f64);
        #[derive(Component)]
        struct Vel(f64);
        #[derive(Component)]
        struct Hp(u32);
        struct Dt(f64);

        fn steer(_dt: Res<Dt>, mut q: Query<&mut Vel>) {
            for v in &mut q {
                v.0 += 1.0;
            }
        }
        fn heal(mut q: Query<&mut Hp>) {
            for hp in &mut q {
                hp.0 += 1;
            }
        }
        fn integrate(dt: Res<Dt>, mut q: Query<(&mut Pos, &Vel)>) {
            for (p, v) in &mut q {
                p.0 += v.0 * dt.0;
            }
        }
        fn spawner(commands: &mut Commands, q: Query<&Hp>) {
            if q.count() < 3 {
                commands.spawn((Hp(0),));
            }
        }
        fn count_hp(q: Query<&Hp>) {
            let _ = q.count();
        }

        fn app(threads: usize) -> App {
            let mut app = App::new();
            app.set_threads(threads);
            app.insert_resource(Dt(0.5));
            for i in 0..10 {
                app.world_mut().spawn((Pos(f64::from(i)), Vel(0.0), Hp(0)));
            }
            app.add_systems(Stage::Update, steer)
                .add_systems(Stage::Update, heal)
                .add_systems(Stage::Update, integrate)
                .add_systems(Stage::Update, spawner)
                .add_systems(Stage::Update, count_hp)
                .add_systems(Stage::Update, |_w: &mut World| {});
            app
        }

        #[test]
        fn batches_keep_order_and_explain_splits() {
            let mut app = app(4);
            app.update();
            let info = app.world().resource::<ScheduleInfo>().unwrap().clone();
            let update = &info
                .stages
                .iter()
                .find(|s| s.stage == Stage::Update)
                .unwrap()
                .batches;
            let names: Vec<Vec<&str>> = update
                .iter()
                .map(|b| {
                    b.systems
                        .iter()
                        .map(|n| n.rsplit("::").next().unwrap())
                        .collect()
                })
                .collect();
            assert_eq!(
                names,
                [
                    vec!["steer", "heal"],
                    vec!["integrate", "spawner"],
                    vec!["count_hp"],
                    vec!["{{closure}}"]
                ]
            );
            let reasons: Vec<&str> = update
                .iter()
                .map(|b| b.reason.as_deref().unwrap_or(""))
                .collect();
            assert!(
                reasons[1].contains("Vel") && reasons[1].contains("steer"),
                "{reasons:?}"
            );
            assert!(reasons[2].contains("Commands"), "{reasons:?}");
            assert!(reasons[3].contains("독점"), "{reasons:?}");
            // 같은 배치의 시스템은 워커에서 돌고 기록된다.
            app.update();
            let stats = app.world().resource::<SystemStats>().unwrap();
            let steer = stats
                .systems
                .iter()
                .find(|s| s.name.ends_with("steer"))
                .unwrap();
            assert!(steer.thread > 0 && steer.runs == 2, "{steer:?}");
        }

        #[test]
        fn one_thread_and_many_threads_give_the_same_world() {
            let run = |threads| {
                let mut app = app(threads);
                for _ in 0..5 {
                    app.update();
                }
                let mut out: Vec<(u32, u64, u32)> = app
                    .world_mut()
                    .query::<(engine_ecs::Entity, &Hp)>()
                    .map(|(e, hp)| (e.index(), 0, hp.0))
                    .collect();
                out.extend(
                    app.world_mut()
                        .query::<(engine_ecs::Entity, &Pos)>()
                        .map(|(e, p)| (e.index(), p.0.to_bits(), 0)),
                );
                out.sort_unstable();
                out
            };
            assert_eq!(run(1), run(4));
        }
    }

    /// 캡처 중인 프레임은 `Commands` 스테이지도 기록한다 (캡처를 시작한 프레임은 그 뒤부터).
    #[test]
    fn profile_capture_records_commands_stage() {
        let mut app = App::new();
        app.set_clock(ClockMode::Fixed(Time::DEFAULT_FIXED_STEP))
            .add_systems(Stage::Commands, |_: &mut engine_ecs::World| {})
            .add_systems(Stage::Update, |_: &mut engine_ecs::World| {});
        app.update();
        app.insert_resource(super::ProfileCapture::new(3, std::path::PathBuf::new()));
        app.update();
        app.update();
        let capture = app.world().resource::<super::ProfileCapture>().unwrap();
        let stages = |frame: u64| -> Vec<&str> {
            capture
                .events
                .iter()
                .filter(|e| e.category == "stage" && e.frame == frame)
                .map(|e| e.name)
                .collect()
        };
        assert_eq!(stages(2), ["Commands", "Update"]);
        assert_eq!(stages(3), ["Commands", "Update"]);
    }

    #[test]
    fn headless_stops_at_frame_limit() {
        let mut app = App::new();
        app.set_clock(ClockMode::Fixed(Time::DEFAULT_FIXED_STEP))
            .set_frame_limit(Some(10));
        assert_eq!(app.run(), AppExit::Success);
    }

    #[test]
    fn exit_request_stops_loop() {
        let mut app = App::new();
        app.set_clock(ClockMode::Fixed(Time::DEFAULT_FIXED_STEP))
            .add_systems(Stage::Update, |w: &mut engine_ecs::World| {
                if w.resource::<Time>().unwrap().frame() == 3 {
                    request_exit(w, AppExit::Error(7));
                }
            });
        assert_eq!(app.run(), AppExit::Error(7));
    }
}
