//! 녹음 탭: 메인 트랙 끝에서 최근 몇 초를 링 버퍼에 남긴다 (AI가 소리를 숫자·파일로 확인).
//!
//! 오디오 스레드는 `try_lock`만 한다 — 게임 쪽이 잡고 있으면 그 블록은 버린다 (소리는 끊기지 않는다).
//! 마스터 볼륨도 여기서 곱한다: kira 메인 트랙은 효과를 볼륨보다 먼저 돌려, 탭이 볼륨 전 소리를 듣게 되기 때문이다.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use kira::Frame;
use kira::effect::{Effect, EffectBuilder};
use kira::info::Info;

/// 링 버퍼: 최근 `capacity`프레임 (스테레오).
#[derive(Debug, Default)]
pub struct Ring {
    frames: VecDeque<[f32; 2]>,
    capacity: usize,
    /// 지금까지 들어온 프레임 수
    pub total: u64,
    /// 버린 블록 수 (잠금 경합)
    pub dropped: u64,
}

impl Ring {
    /// 최근 `capacity`프레임을 담는 버퍼.
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        Self {
            frames: VecDeque::with_capacity(capacity),
            capacity,
            total: 0,
            dropped: 0,
        }
    }

    fn push(&mut self, frames: &[Frame]) {
        for f in frames {
            if self.frames.len() == self.capacity {
                self.frames.pop_front();
            }
            self.frames.push_back([f.left, f.right]);
        }
        self.total += frames.len() as u64;
    }

    /// 마지막 `count`프레임 (모자라면 있는 만큼).
    #[must_use]
    pub fn last(&self, count: usize) -> Vec<[f32; 2]> {
        let skip = self.frames.len().saturating_sub(count);
        self.frames.iter().skip(skip).copied().collect()
    }
}

/// 공유 링 버퍼.
pub type SharedRing = Arc<Mutex<Ring>>;

/// 마스터 볼륨 (진폭 배율, f32 비트). 게임 쪽이 쓰고 오디오 스레드가 읽는다.
pub type SharedGain = Arc<AtomicU32>;

/// 진폭 배율을 쓴다.
pub fn set_gain(gain: &SharedGain, amplitude: f32) {
    gain.store(amplitude.to_bits(), Ordering::Relaxed);
}

struct Tap {
    ring: SharedRing,
    gain: SharedGain,
    /// 직전 블록 끝의 배율 (블록 안에서 선형으로 바꿔 딸깍 소리를 막는다)
    current: f32,
}

impl Effect for Tap {
    #[expect(clippy::cast_precision_loss, reason = "블록 길이는 작다")]
    fn process(&mut self, input: &mut [Frame], _dt: f64, _info: &Info) {
        let target = f32::from_bits(self.gain.load(Ordering::Relaxed));
        if (target - self.current).abs() > f32::EPSILON || (target - 1.0).abs() > f32::EPSILON {
            let n = input.len().max(1) as f32;
            for (i, frame) in input.iter_mut().enumerate() {
                let g = self.current + (target - self.current) * (i + 1) as f32 / n;
                *frame *= g;
            }
            self.current = target;
        }
        match self.ring.try_lock() {
            Ok(mut ring) => ring.push(input),
            Err(_) => {
                if let Ok(mut ring) = self.ring.lock() {
                    ring.dropped += 1;
                }
            }
        }
    }
}

/// 메인 트랙에 다는 탭 효과 (마스터 볼륨 + 녹음).
pub(crate) struct TapBuilder(pub SharedRing, pub SharedGain);

impl EffectBuilder for TapBuilder {
    type Handle = ();

    fn build(self) -> (Box<dyn Effect>, Self::Handle) {
        (
            Box::new(Tap {
                ring: self.0,
                gain: self.1,
                current: 1.0,
            }),
            (),
        )
    }
}

/// 소리 구간의 크기 통계.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Levels {
    /// 채널별 RMS (0..1)
    pub rms: [f32; 2],
    /// 채널별 최대 절댓값
    pub peak: [f32; 2],
}

/// 채널별 RMS·최대값.
#[must_use]
#[expect(clippy::cast_precision_loss, reason = "샘플 수 → 평균")]
pub fn levels(frames: &[[f32; 2]]) -> Levels {
    if frames.is_empty() {
        return Levels::default();
    }
    let mut sum = [0.0f64; 2];
    let mut peak = [0.0f32; 2];
    for f in frames {
        for c in 0..2 {
            sum[c] += f64::from(f[c]) * f64::from(f[c]);
            peak[c] = peak[c].max(f[c].abs());
        }
    }
    let n = frames.len() as f64;
    #[expect(clippy::cast_possible_truncation, reason = "0..1 범위")]
    let rms = [(sum[0] / n).sqrt() as f32, (sum[1] / n).sqrt() as f32];
    Levels { rms, peak }
}

/// 16비트 스테레오 PCM WAV 바이트.
#[must_use]
#[expect(
    clippy::cast_possible_truncation,
    reason = "샘플은 -1..1로 자른 뒤 i16로"
)]
pub fn encode_wav(frames: &[[f32; 2]], sample_rate: u32) -> Vec<u8> {
    let data_len = u32::try_from(frames.len() * 4).unwrap_or(u32::MAX);
    let mut out = Vec::with_capacity(44 + frames.len() * 4);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&2u16.to_le_bytes()); // 채널
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * 4).to_le_bytes());
    out.extend_from_slice(&4u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for f in frames {
        for s in f {
            let v = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    out
}
