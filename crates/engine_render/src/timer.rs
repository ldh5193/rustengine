//! GPU 시간 측정: 패스 경계마다 타임스탬프를 찍고 몇 프레임 뒤에 읽는다.

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use crate::gpu;

/// GPU 시간 측정에 필요한 기능 (패스 밖에서 타임스탬프 찍기).
pub(crate) const TIMER_FEATURES: wgpu::Features =
    wgpu::Features::TIMESTAMP_QUERY.union(wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS);
/// 한 프레임에 찍는 타임스탬프 수 한도 (패스 수 + 1).
const MAX_STAMPS: u32 = 48;
/// 타임스탬프 하나 (u64)의 크기.
const STAMP_BYTES: u64 = 8;

/// 읽기 버퍼 상태: 비어 있음 → 복사 기록됨 → 매핑 중 → 읽을 수 있음.
const FREE: u8 = 0;
const RESOLVED: u8 = 1;
const READY: u8 = 2;
const MAPPING: u8 = 3;

/// 패스 경계 타임스탬프와 읽기 버퍼.
pub(crate) struct GpuTimer {
    queries: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    readbacks: Vec<TimerReadback>,
    period_ns: f32,
    /// 이번 프레임에 찍은 패스 이름 (타임스탬프는 하나 더 많다)
    frame: Vec<&'static str>,
    /// 마지막으로 읽은 프레임의 패스별 시간 (ns)
    passes: Vec<(&'static str, u64)>,
    latest_ns: Option<u64>,
}

struct TimerReadback {
    buffer: wgpu::Buffer,
    state: Arc<AtomicU8>,
    names: Vec<&'static str>,
}

impl GpuTimer {
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let bytes = STAMP_BYTES * u64::from(MAX_STAMPS);
        let readbacks = (0..3)
            .map(|_| TimerReadback {
                buffer: gpu::buffer(
                    device,
                    "gpu timer readback",
                    bytes,
                    wgpu::BufferUsages::MAP_READ,
                ),
                state: Arc::new(AtomicU8::new(FREE)),
                names: Vec::new(),
            })
            .collect();
        Self {
            queries: device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("gpu timer"),
                ty: wgpu::QueryType::Timestamp,
                count: MAX_STAMPS,
            }),
            resolve: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("gpu timer resolve"),
                size: bytes,
                usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            }),
            readbacks,
            period_ns: queue.get_timestamp_period(),
            frame: Vec::new(),
            passes: Vec::new(),
            latest_ns: None,
        }
    }

    /// 마지막으로 읽은 프레임의 GPU 시간 (ns).
    pub(crate) fn latest_ns(&self) -> Option<u64> {
        self.latest_ns
    }

    /// 마지막으로 읽은 프레임에서 그 패스가 쓴 시간 (ns).
    pub(crate) fn pass_ns(&self, name: &str) -> Option<u64> {
        self.passes
            .iter()
            .find(|(pass, _)| *pass == name)
            .map(|(_, ns)| *ns)
    }

    /// `slot`번째 경계의 시각을 찍는다 (한도를 넘으면 찍지 않는다).
    pub(crate) fn stamp(&self, encoder: &mut wgpu::CommandEncoder, slot: usize) {
        if let Ok(slot) = u32::try_from(slot)
            && slot < MAX_STAMPS
        {
            encoder.write_timestamp(&self.queries, slot);
        }
    }

    /// 이번 프레임에 그린 패스 이름을 순서대로 적는다.
    pub(crate) fn set_frame(&mut self, names: impl Iterator<Item = &'static str>) {
        self.frame = names.take(MAX_STAMPS as usize - 1).collect();
    }

    /// 도착한 읽기 버퍼에서 패스별 시간을 꺼낸다.
    pub(crate) fn poll(&mut self, device: &wgpu::Device) {
        // 매핑 콜백만 돌린다: 실패하면 읽기 버퍼가 READY가 되지 않아 이번 측정을 건너뛸 뿐이다.
        let _ = device.poll(wgpu::PollType::Poll);
        for readback in &self.readbacks {
            if readback.state.load(Ordering::Acquire) != READY {
                continue;
            }
            let count = readback.names.len() + 1;
            let ticks: Vec<u64> = match readback.buffer.get_mapped_range(..) {
                Ok(data) => data
                    .as_chunks::<8>()
                    .0
                    .iter()
                    .take(count)
                    .map(|chunk| u64::from_le_bytes(*chunk))
                    .collect(),
                Err(_) => Vec::new(),
            };
            readback.buffer.unmap();
            readback.state.store(FREE, Ordering::Release);
            if ticks.len() != count || ticks.windows(2).any(|w| w[1] < w[0]) {
                continue;
            }
            let period = f64::from(self.period_ns);
            #[expect(
                clippy::cast_precision_loss,
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "틱 차이는 음이 아니고 한 프레임 안이라 f64·u64 범위에 든다 (표시용)"
            )]
            let ns = |from: u64, to: u64| ((to - from) as f64 * period) as u64;
            self.passes = readback
                .names
                .iter()
                .zip(ticks.windows(2))
                .map(|(name, w)| (*name, ns(w[0], w[1])))
                .collect();
            if let (Some(first), Some(last)) = (ticks.first(), ticks.last()) {
                self.latest_ns = Some(ns(*first, *last));
            }
        }
    }

    /// 이번 프레임 타임스탬프를 빈 읽기 버퍼로 복사한다.
    pub(crate) fn resolve(&mut self, encoder: &mut wgpu::CommandEncoder) {
        let names = std::mem::take(&mut self.frame);
        let Some(readback) = self
            .readbacks
            .iter_mut()
            .find(|r| r.state.load(Ordering::Acquire) == FREE)
        else {
            return;
        };
        let count = u32::try_from(names.len() + 1)
            .unwrap_or(MAX_STAMPS)
            .min(MAX_STAMPS);
        encoder.resolve_query_set(&self.queries, 0..count, &self.resolve, 0);
        encoder.copy_buffer_to_buffer(
            &self.resolve,
            0,
            &readback.buffer,
            0,
            STAMP_BYTES * u64::from(count),
        );
        readback.names = names;
        readback.state.store(RESOLVED, Ordering::Release);
    }

    /// 제출한 뒤: 복사한 버퍼를 읽기 시작한다.
    pub(crate) fn after_submit(&self) {
        for TimerReadback { buffer, state, .. } in &self.readbacks {
            if state
                .compare_exchange(RESOLVED, MAPPING, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                let state = Arc::clone(state);
                buffer.map_async(wgpu::MapMode::Read, .., move |result| {
                    state.store(if result.is_ok() { READY } else { FREE }, Ordering::Release);
                });
            }
        }
    }
}
