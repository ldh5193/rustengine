//! 스테이지 스케줄: 등록 순서를 지키며 접근이 겹치지 않는 시스템을 배치로 묶어 함께 실행한다.

use engine_platform::time::Instant;
use std::ops::Range;

use engine_ecs::World;
use engine_ecs::system::{
    BatchRunner, BoxedSystem, JobTiming, ParamSystem, SystemKind, short_name,
};
use smallvec::SmallVec;

use crate::Stage;
use crate::stats::{Recorder, SystemTiming, nanos};

pub(crate) struct SystemEntry {
    pub name: &'static str,
    pub system: BoxedSystem,
    pub timing: SystemTiming,
}

impl SystemEntry {
    pub fn new(stage: Stage, system: BoxedSystem) -> Self {
        Self {
            name: system.name,
            timing: SystemTiming::new(stage, system.name, system.hot_patchable),
            system,
        }
    }

    pub fn run(&mut self, world: &mut World) {
        engine_diag::profile_scope!(self.name);
        self.system.run(world);
    }
}

/// 배치 하나 (스테이지 안 연속한 시스템 구간).
#[derive(Debug, Clone)]
pub(crate) struct Batch {
    pub range: Range<usize>,
    /// 앞 배치와 나뉜 이유 (첫 배치는 `None`).
    pub reason: Option<String>,
}

/// 한 스테이지의 시스템과 배치 계획.
#[derive(Default)]
pub(crate) struct StageSchedule {
    pub systems: Vec<SystemEntry>,
    pub batches: Vec<Batch>,
    dirty: bool,
    runner: BatchRunner,
    timings: Vec<JobTiming>,
}

impl StageSchedule {
    pub fn push(&mut self, entry: SystemEntry) {
        self.systems.push(entry);
        self.dirty = true;
    }

    /// 시스템이 추가됐으면 배치를 다시 계산한다. 다시 계산했으면 `true`.
    pub fn plan(&mut self) -> bool {
        if !self.dirty {
            return false;
        }
        self.dirty = false;
        self.batches = plan(&self.systems);
        for (index, batch) in self.batches.iter().enumerate() {
            for entry in &mut self.systems[batch.range.clone()] {
                entry.timing.batch = u32::try_from(index).unwrap_or(u32::MAX);
            }
        }
        true
    }

    /// 배치 순서대로 실행한다. `start`는 스테이지 시작 시각, 반환은 끝 시각.
    pub fn run(
        &mut self,
        world: &mut World,
        recorder: &mut Recorder,
        parallel: bool,
        mut start: Instant,
    ) -> Instant {
        for index in 0..self.batches.len() {
            let range = self.batches[index].range.clone();
            if parallel && range.len() > 1 {
                self.run_batch(range, world, recorder);
                start = Instant::now();
            } else {
                for entry in &mut self.systems[range] {
                    entry.run(world);
                    let end = Instant::now();
                    entry.timing.record(nanos(end - start), None);
                    recorder.span("system", entry.name, start, end, 0);
                    start = end;
                }
            }
        }
        start
    }

    fn run_batch(&mut self, range: Range<usize>, world: &mut World, recorder: &mut Recorder) {
        engine_diag::profile_scope!("batch");
        let len = range.len();
        if self.timings.len() < len {
            self.timings.resize(len, JobTiming::default());
        }
        {
            let mut systems: SmallVec<[&mut dyn ParamSystem; 16]> = self.systems[range.clone()]
                .iter_mut()
                .filter_map(|entry| match &mut entry.system.kind {
                    SystemKind::Params(system) => Some(&mut **system as &mut dyn ParamSystem),
                    SystemKind::Exclusive(_) => None,
                })
                .collect();
            engine_diag::engine_check!(systems.len() == len, "배치에 독점 시스템이 섞였습니다");
            self.runner
                .run(world, &mut systems, &mut self.timings[..len]);
        }
        for (entry, timing) in self.systems[range].iter_mut().zip(&self.timings) {
            let (Some(start), Some(end)) = (timing.start, timing.end) else {
                continue;
            };
            let thread = timing
                .worker
                .map(|w| u32::try_from(w + 1).unwrap_or(u32::MAX));
            entry.timing.record(nanos(end - start), thread);
            recorder.span("system", entry.name, start, end, thread.unwrap_or(0));
            recorder.worker_allocations += timing.allocations;
        }
    }
}

/// 시스템 목록을 순서대로 탐욕적으로 배치로 나눈다.
fn plan(systems: &[SystemEntry]) -> Vec<Batch> {
    let mut batches = Vec::new();
    let mut start = 0;
    let mut start_reason = None;
    let mut closed: Option<String> = None;
    for (i, entry) in systems.iter().enumerate() {
        let reason = if i == start {
            None
        } else if let Some(why) = &closed {
            Some(why.clone())
        } else {
            match entry.system.access() {
                None => Some("독점 시스템 (fn(&mut World))은 혼자 실행".to_owned()),
                Some(access) => systems[start..i].iter().find_map(|earlier| {
                    let earlier_access = earlier.system.access()?;
                    access
                        .overlap(earlier_access)
                        .map(|what| format!("{what} — `{}`와 겹침", short_name(earlier.name)))
                }),
            }
        };
        if let Some(reason) = reason {
            batches.push(Batch {
                range: start..i,
                reason: start_reason.take(),
            });
            start = i;
            start_reason = Some(reason);
        }
        closed = match entry.system.access() {
            None => Some(format!(
                "앞의 `{}`가 독점 시스템 (fn(&mut World))",
                short_name(entry.name)
            )),
            Some(access) if access.is_deferred() => Some(format!(
                "앞의 `{}`가 지연 명령(Commands)을 씀 — 그 효과를 봐야 함",
                short_name(entry.name)
            )),
            Some(_) => None,
        };
    }
    if start < systems.len() {
        batches.push(Batch {
            range: start..systems.len(),
            reason: start_reason,
        });
    }
    batches
}
