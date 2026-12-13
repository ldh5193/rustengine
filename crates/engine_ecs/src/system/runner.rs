//! 병렬 배치 실행: 서로 겹치지 않는 시스템을 잡으로 나눠 돌린다.

use engine_platform::time::Instant;

use smallvec::SmallVec;

use crate::world::World;

use super::context::{ResourceStore, put_resources, take_resources};
use super::{CtxBuffers, ParamSystem};

/// 워커로 보낼 수 있는 한 번의 시스템 실행 (매개변수를 이미 꺼내 둔 함수 호출).
pub type Job<'w> = Box<dyn FnOnce() + Send + 'w>;

/// 배치 안 시스템 하나가 실제로 돈 기록.
#[derive(Debug, Clone, Copy, Default)]
pub struct JobTiming {
    /// 시작 시각 (건너뛰었으면 `None`).
    pub start: Option<Instant>,
    /// 끝난 시각.
    pub end: Option<Instant>,
    /// 실행한 워커 번호 (`worker-N`). 부른 스레드에서 돌았으면 `None`.
    pub worker: Option<usize>,
    /// 그 스레드에서 일어난 힙 할당 수 (`alloc-stats`가 켜졌을 때만).
    pub allocations: u64,
}

/// 접근이 겹치지 않는 시스템 묶음(배치)을 워커에서 함께 실행한다.
#[derive(Default)]
pub struct BatchRunner {
    buffers: CtxBuffers,
    store: ResourceStore,
}

impl BatchRunner {
    /// `systems`를 함께 실행하고 각자의 기록을 `timings`(같은 길이)에 쓴다.
    pub fn run(
        &mut self,
        world: &mut World,
        systems: &mut [&mut dyn ParamSystem],
        timings: &mut [JobTiming],
    ) {
        let ready: SmallVec<[bool; 16]> = systems.iter_mut().map(|s| s.ready(world)).collect();
        for (system, &ok) in systems.iter().zip(&ready) {
            if ok {
                take_resources(world, system.access(), &mut self.store);
            }
        }
        {
            let mut ctx = self.buffers.lend(world, &mut self.store);
            let mut jobs: SmallVec<[(Option<Job<'_>>, &mut JobTiming); 16]> = SmallVec::new();
            for ((system, &ok), timing) in systems.iter_mut().zip(&ready).zip(timings.iter_mut()) {
                *timing = JobTiming::default();
                if ok {
                    jobs.push((Some(system.job(&mut ctx)), timing));
                }
            }
            engine_platform::jobs::for_each_on_workers(&mut jobs, &|(job, timing)| {
                let before = engine_platform::alloc::thread_allocations();
                let start = Instant::now();
                if let Some(job) = job.take() {
                    job();
                }
                timing.end = Some(Instant::now());
                timing.start = Some(start);
                timing.worker = engine_platform::jobs::worker_index();
                timing.allocations = before
                    .zip(engine_platform::alloc::thread_allocations())
                    .map_or(0, |(before, after)| after - before);
            });
            drop(jobs);
            self.buffers.give_back(ctx);
        }
        put_resources(world, &mut self.store);
        for system in systems.iter_mut() {
            system.finish(world);
        }
    }
}
