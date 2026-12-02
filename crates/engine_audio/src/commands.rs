//! `audio.*` 명령: 소리 상태 조사, 재생, 캡처(WAV + 크기), 볼륨.

use engine_command::{Access, Command, CommandContext, CommandError, Json, codes, json};
use engine_ecs::Name;
use engine_reflect::Reflect;
use glam::DVec3;

use crate::tap::{encode_wav, levels};
use crate::{Audio, AudioEngine, AudioSettings, CAPTURE_SECONDS, PlayRequest};

fn engine<'a>(ctx: &'a CommandContext<'_>) -> Result<&'a AudioEngine, CommandError> {
    ctx.world.resource::<AudioEngine>().ok_or_else(|| {
        CommandError::new(
            codes::INTERNAL,
            "AudioEngine이 없습니다 (AudioPlugin이 없거나 믹서를 만들지 못함)",
        )
    })
}

fn round3(v: f32) -> f64 {
    (f64::from(v) * 1000.0).round() / 1000.0
}

/// 오디오 출력 방식, 리스너, 재생 중인 소리 목록을 본다.
#[derive(Reflect, Default)]
pub struct AudioStatus {}

impl Command for AudioStatus {
    const NAME: &'static str = "audio.status";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let engine = engine(ctx)?;
        let world = &*ctx.world;
        let origin = engine.listener_at.map_or(DVec3::ZERO, |(_, p)| p);
        let voices: Vec<Json> = engine
            .voices
            .iter()
            .map(|v| {
                json!({
                    "id": v.id,
                    "entity": v.entity.map(|e| e.to_string()),
                    "name": v.entity.and_then(|e| world.get::<Name>(e)).map(|n| n.as_str().to_owned()),
                    "clip": v.clip,
                    "state": format!("{:?}", v.handle.state()),
                    "seconds": (v.handle.position() * 1000.0).round() / 1000.0,
                    "looping": v.looping,
                    "volume_db": v.volume_db,
                    "position": v.position.map(|p| json!([p.x, p.y, p.z])),
                    "distance": v.position.map(|p| ((p - origin).length() * 1000.0).round() / 1000.0),
                    "started_frame": v.started_frame,
                })
            })
            .collect();
        let (master_db, muted) = engine.master();
        let ring = engine.ring.lock().map_or((0, 0), |r| (r.total, r.dropped));
        Ok(json!({
            "mode": engine.mode(),
            "sample_rate": engine.sample_rate(),
            "master_db": master_db,
            "muted": muted,
            "listener": engine.listener_at.map(|(e, p)| json!({
                "entity": e.to_string(),
                "name": world.get::<Name>(e).map(|n| n.as_str().to_owned()),
                "position": [p.x, p.y, p.z],
            })),
            "voices": voices,
            "captured_frames": ring.0,
            "dropped_blocks": ring.1,
        }))
    }
}

/// 소리를 한 번 재생한다. 위치를 주면 3D, 없으면 가운데.
#[derive(Reflect, Default)]
pub struct AudioPlay {
    /// 소리 파일 (에셋 폴더 기준, 예: "audio/hit.wav")
    clip: String,
    /// 위치 x (m, 셋 다 주면 3D)
    x: Option<f64>,
    /// 위치 y
    y: Option<f64>,
    /// 위치 z
    z: Option<f64>,
    /// 크기 (dB, 기본 0)
    volume_db: Option<f32>,
    /// 재생 속도 (기본 1)
    pitch: Option<f32>,
}

impl Command for AudioPlay {
    const NAME: &'static str = "audio.play";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let position = match (self.x, self.y, self.z) {
            (Some(x), Some(y), Some(z)) => Some(DVec3::new(x, y, z)),
            _ => None,
        };
        let request = PlayRequest {
            position,
            volume_db: self.volume_db.unwrap_or(0.0),
            pitch: self.pitch.unwrap_or(1.0),
            ..PlayRequest::new(&self.clip)
        };
        let audio = ctx.world.resource_mut::<Audio>().ok_or_else(|| {
            CommandError::new(codes::INTERNAL, "Audio가 없습니다 (AudioPlugin 필요)")
        })?;
        audio.play_with(request);
        Ok(json!({ "queued": self.clip, "spatial": position.is_some(),
                   "hint": "프레임 끝에 재생됩니다. 멈춘 상태면 time.step으로 진행" }))
    }
}

/// 최근 소리를 WAV로 저장하고 크기(채널별 RMS·최대값, 0.1초 크기 곡선)를 잰다.
#[derive(Reflect, Default)]
pub struct AudioCapture {
    /// 몇 초 (기본 1, 최대 10)
    seconds: Option<f32>,
    /// 저장할 WAV 경로 (없으면 저장하지 않고 숫자만)
    path: Option<String>,
}

impl Command for AudioCapture {
    const NAME: &'static str = "audio.capture";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let engine = engine(ctx)?;
        let rate = engine.sample_rate();
        #[expect(clippy::cast_precision_loss, reason = "최대 10초")]
        let seconds = self
            .seconds
            .unwrap_or(1.0)
            .clamp(0.01, CAPTURE_SECONDS as f32);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "양수 초 × 샘플레이트"
        )]
        let count = (f64::from(seconds) * f64::from(rate)) as usize;
        let frames = engine
            .ring
            .lock()
            .map(|r| r.last(count))
            .map_err(|_| CommandError::new(codes::INTERNAL, "녹음 버퍼 잠금 실패"))?;
        let whole = levels(&frames);
        let window = (rate / 10) as usize;
        let envelope: Vec<f64> = frames
            .chunks(window.max(1))
            .map(|chunk| {
                let l = levels(chunk);
                round3(l.rms[0].max(l.rms[1]))
            })
            .collect();
        let mut saved = Json::Null;
        if let Some(path) = &self.path {
            let bytes = encode_wav(&frames, rate);
            engine_platform::fs::write_output_file(std::path::Path::new(path), &bytes).map_err(
                |e| CommandError::new(codes::INTERNAL, format!("{path} 저장 실패: {e}")),
            )?;
            saved = json!(path);
        }
        #[expect(clippy::cast_precision_loss, reason = "프레임 수 → 초")]
        let got = frames.len() as f64 / f64::from(rate);
        Ok(json!({
            "path": saved,
            "seconds": (got * 1000.0).round() / 1000.0,
            "sample_rate": rate,
            "rms": [round3(whole.rms[0]), round3(whole.rms[1])],
            "peak": [round3(whole.peak[0]), round3(whole.peak[1])],
            "envelope": envelope,
            "silent": whole.peak[0].max(whole.peak[1]) < 1e-4,
        }))
    }
}

/// 마스터 볼륨·음소거를 바꾼다 (없으면 지금 값만 알려 준다).
#[derive(Reflect, Default)]
pub struct AudioVolume {
    /// 마스터 크기 (dB)
    db: Option<f32>,
    /// 음소거
    muted: Option<bool>,
}

impl Command for AudioVolume {
    const NAME: &'static str = "audio.volume";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let settings = ctx.world.resource_mut::<AudioSettings>().ok_or_else(|| {
            CommandError::new(
                codes::INTERNAL,
                "AudioSettings가 없습니다 (AudioPlugin 필요)",
            )
        })?;
        if let Some(db) = self.db {
            settings.master_db = db;
        }
        if let Some(muted) = self.muted {
            settings.muted = muted;
        }
        Ok(json!({ "master_db": settings.master_db, "muted": settings.muted }))
    }
}
