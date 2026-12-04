//! `cargo xtask gen-sounds`: 예제 효과음(`assets/audio/*.wav`)을 코드로 합성한다.

use std::f32::consts::TAU;
use std::path::Path;

use anyhow::{Context, Result};

const RATE: u32 = 32_000;
const RATE_F: f32 = 32_000.0;

struct Noise(u32);

impl Noise {
    #[expect(clippy::cast_precision_loss, reason = "잡음 값")]
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 as f32 / u32::MAX as f32) * 2.0 - 1.0
    }
}

#[expect(clippy::cast_precision_loss, reason = "샘플 번호 → 초")]
fn time(i: usize) -> f32 {
    i as f32 / RATE as f32
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "초 → 샘플 수"
)]
fn samples(seconds: f32) -> usize {
    (seconds * RATE as f32) as usize
}

fn fade(buf: &mut [f32]) {
    let n = samples(0.004).min(buf.len() / 2);
    let len = buf.len();
    for i in 0..n {
        #[expect(clippy::cast_precision_loss, reason = "작은 수")]
        let g = i as f32 / n as f32;
        buf[i] *= g;
        buf[len - 1 - i] *= g;
    }
}

fn impact() -> Vec<f32> {
    let mut noise = Noise(0x1234_5678);
    let mut phase = 0.0f32;
    let mut low = 0.0f32;
    let mut out: Vec<f32> = (0..samples(0.3))
        .map(|i| {
            let t = time(i);
            let freq = 60.0 + 90.0 * (-t * 18.0).exp();
            phase += TAU * freq / RATE_F;
            low += (noise.next() - low) * 0.25;
            let body = phase.sin() * (-t * 14.0).exp();
            let click = low * (-t * 60.0).exp();
            (body * 0.75 + click * 0.9) * 0.9
        })
        .collect();
    fade(&mut out);
    out
}

fn shot() -> Vec<f32> {
    let mut phase = 0.0f32;
    let mut out: Vec<f32> = (0..samples(0.09))
        .map(|i| {
            let t = time(i);
            let freq = 1200.0 - 7000.0 * t;
            phase += TAU * freq.max(300.0) / RATE_F;
            let square = if phase.sin() >= 0.0 { 1.0 } else { -1.0 };
            square * 0.35 * (-t * 25.0).exp()
        })
        .collect();
    fade(&mut out);
    out
}

fn chime() -> Vec<f32> {
    let mut out: Vec<f32> = (0..samples(0.35))
        .map(|i| {
            let t = time(i);
            let first = (TAU * 660.0 * t).sin() * (-t * 9.0).exp();
            let second = if t > 0.07 {
                (TAU * 990.0 * (t - 0.07)).sin() * (-(t - 0.07) * 7.0).exp()
            } else {
                0.0
            };
            (first + second) * 0.4
        })
        .collect();
    fade(&mut out);
    out
}

fn hum() -> Vec<f32> {
    (0..samples(1.0))
        .map(|i| {
            let t = time(i);
            let wobble = 1.0 + 0.15 * (TAU * 2.0 * t).sin();
            ((TAU * 110.0 * t).sin() * 0.25 + (TAU * 165.0 * t).sin() * 0.125) * wobble
        })
        .collect()
}

fn whoosh() -> Vec<f32> {
    let mut noise = Noise(0x0bad_cafe);
    let mut low = 0.0f32;
    let total = 0.25;
    let mut out: Vec<f32> = (0..samples(total))
        .map(|i| {
            let t = time(i);
            let amount = 0.05 + 0.4 * (t / total);
            low += (noise.next() - low) * amount;
            low * (std::f32::consts::PI * t / total).sin() * 0.8
        })
        .collect();
    fade(&mut out);
    out
}

/// 4초 반복 음악: 8분음표 아르페지오(가단조) + 마디마다 베이스.
fn music() -> Vec<f32> {
    const NOTES: [f32; 16] = [
        220.0, 261.63, 329.63, 392.0, 329.63, 261.63, 220.0, 261.63, 174.61, 220.0, 261.63, 329.63,
        196.0, 246.94, 293.66, 246.94,
    ];
    const BASS: [f32; 4] = [110.0, 110.0, 87.31, 98.0];
    let step = 0.25;
    (0..samples(4.0))
        .map(|i| {
            let t = time(i);
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "음표 번호"
            )]
            let n = ((t / step) as usize).min(NOTES.len() - 1);
            #[expect(clippy::cast_precision_loss, reason = "음표 번호 → 초")]
            let local = t - n as f32 * step;
            let f = NOTES[n];
            let lead = ((TAU * f * t).sin() + 0.3 * (TAU * 2.0 * f * t).sin())
                * (-local * 6.0).exp()
                * (local * 400.0).min(1.0);
            let bar = BASS[(n / 4).min(3)];
            let bass = (TAU * bar * t).sin() * 0.5;
            (lead * 0.3 + bass * 0.25) * 0.8
        })
        .collect()
}

#[expect(clippy::cast_possible_truncation, reason = "-1..1 → i16")]
fn wav(samples: &[f32]) -> Vec<u8> {
    let data = u32::try_from(samples.len() * 2).unwrap_or(u32::MAX);
    let mut out = Vec::with_capacity(44 + samples.len() * 2);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&RATE.to_le_bytes());
    out.extend_from_slice(&(RATE * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    for s in samples {
        out.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes());
    }
    out
}

/// 효과음 파일을 쓴다.
pub fn run(root: &Path) -> Result<()> {
    let dir = root.join("assets").join("audio");
    std::fs::create_dir_all(&dir)?;
    let sounds: [(&str, Vec<f32>); 6] = [
        ("impact.wav", impact()),
        ("shot.wav", shot()),
        ("kill.wav", chime()),
        ("hum.wav", hum()),
        ("throw.wav", whoosh()),
        ("music.wav", music()),
    ];
    for (name, samples) in sounds {
        let path = dir.join(name);
        std::fs::write(&path, wav(&samples)).with_context(|| format!("{} 쓰기", path.display()))?;
        println!("    {} ({:.2}초)", path.display(), time(samples.len()));
    }
    Ok(())
}
