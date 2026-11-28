//! kira 믹서와 출력 두 가지, 목소리(재생 중인 소리) 관리, 프레임마다 도는 시스템.
//!
//! | 출력 | 언제 | 시간 |
//! |---|---|---|
//! | 장치 (`device` 기능, cpal) | 창 모드 | 실제 시간 (오디오 스레드) |
//! | 게임 시간 | 헤드리스, 장치를 못 열었을 때 | 프레임마다 `elapsed × 48000`까지 직접 뽑는다 → 결정적, 멈추면 소리도 멈춤 |
//!
//! 공간 음향은 렌더러와 같은 정밀도 규칙(설계 §4.13)을 따른다: 리스너를 원점에 두고 소스 위치를 f64로 뺀 뒤 f32로 넘긴다.
//! 거리 감쇠는 UE 기본(Linear)과 같이 **진폭이 직선으로** 줄어든다: 최소 거리 안 1, 최대 거리 밖 0, 가운데면 0.5.
//! (kira 기본은 dB가 직선이라 절반 거리에서 -30 dB — 너무 빨리 작아진다.)

use std::collections::HashMap;
use std::io::Cursor;
use std::sync::{Arc, Mutex};

use engine_asset::{AssetId, AssetRef, AssetServer};
use engine_ecs::{Entity, World};
use engine_transform::GlobalTransform;
use glam::{DVec3, Quat, Vec3};
use kira::backend::{Backend, Renderer};
use kira::listener::ListenerHandle;
use kira::sound::PlaybackState;
use kira::sound::static_sound::{StaticSoundData, StaticSoundHandle};
use kira::track::{
    MainTrackBuilder, SpatialTrackBuilder, SpatialTrackDistances, SpatialTrackHandle,
};
use kira::{AudioManager, AudioManagerSettings, Capacities, Decibels, PlaybackRate, Tween};

use crate::tap::{Ring, SharedGain, SharedRing, TapBuilder, set_gain};
use crate::{Audio, AudioListener, AudioSettings, AudioSource, PlayRequest};

/// 게임 시간 구동 출력의 샘플레이트.
pub const CLOCK_SAMPLE_RATE: u32 = 48_000;
/// 링 버퍼 길이 (초).
pub const CAPTURE_SECONDS: usize = 10;

type SharedRenderer = Arc<Mutex<Option<Renderer>>>;

/// 게임 시간 구동 백엔드: 렌더러를 받아 두기만 한다 (게임 쪽이 프레임마다 뽑는다).
pub struct ClockBackend {
    renderer: SharedRenderer,
}

impl Backend for ClockBackend {
    type Settings = SharedRenderer;
    type Error = String;

    fn setup(settings: Self::Settings, _buffer: usize) -> Result<(Self, u32), Self::Error> {
        Ok((Self { renderer: settings }, CLOCK_SAMPLE_RATE))
    }

    fn start(&mut self, renderer: Renderer) -> Result<(), Self::Error> {
        let mut slot = self
            .renderer
            .lock()
            .map_err(|_| "렌더러 잠금 실패".to_owned())?;
        *slot = Some(renderer);
        Ok(())
    }
}

enum Output {
    #[cfg(feature = "device")]
    Device(AudioManager<kira::backend::cpal::CpalBackend>),
    Clock(AudioManager<ClockBackend>, SharedRenderer),
}

macro_rules! manager {
    ($output:expr, $m:ident => $body:expr) => {
        match $output {
            #[cfg(feature = "device")]
            Output::Device($m) => $body,
            Output::Clock($m, _) => $body,
        }
    };
}

/// 재생 중인 소리 하나.
pub(crate) struct Voice {
    pub id: u64,
    /// `AudioSource` 엔티티 (한 번 재생이면 `None`)
    pub entity: Option<Entity>,
    pub clip: String,
    pub handle: StaticSoundHandle,
    pub track: Option<SpatialTrackHandle>,
    /// 월드 위치 (공간 음향)
    pub position: Option<DVec3>,
    pub volume_db: f32,
    pub min_distance: f32,
    pub max_distance: f32,
    pub looping: bool,
    pub started_frame: u64,
}

struct Clip {
    data: StaticSoundData,
}

/// 오디오 리소스: 믹서·클립 캐시·목소리·녹음 탭.
pub struct AudioEngine {
    output: Mutex<Output>,
    listener: Option<Mutex<ListenerHandle>>,
    clips: HashMap<AssetId, Result<Clip, String>>,
    pub(crate) voices: Vec<Voice>,
    /// `AudioSource` 엔티티 → 설정 (바뀌면 다시 재생)
    sources: HashMap<u64, AudioSource>,
    pub(crate) ring: SharedRing,
    gain: SharedGain,
    /// 게임 시간 구동에서 지금까지 뽑은 프레임 수
    rendered: u64,
    next_id: u64,
    pub(crate) listener_at: Option<(Entity, DVec3)>,
    paused: bool,
    master_db: f32,
    muted: bool,
    scratch: Vec<f32>,
}

impl std::fmt::Debug for AudioEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioEngine")
            .field("mode", &self.mode())
            .field("voices", &self.voices.len())
            .finish_non_exhaustive()
    }
}

fn settings<B: Backend>(
    ring: &SharedRing,
    gain: &SharedGain,
    backend: B::Settings,
) -> AudioManagerSettings<B> {
    AudioManagerSettings {
        capacities: Capacities {
            sub_track_capacity: 256,
            ..Capacities::default()
        },
        main_track_builder: MainTrackBuilder::new()
            .sound_capacity(256)
            .with_effect(TapBuilder(Arc::clone(ring), Arc::clone(gain))),
        internal_buffer_size: 128,
        backend_settings: backend,
    }
}

impl AudioEngine {
    /// 출력을 연다. `device`면 장치(cpal)를 먼저 시도하고, 못 열면 게임 시간 구동으로 내려간다.
    #[must_use]
    pub fn new(device: bool) -> Option<Self> {
        let ring: SharedRing = Arc::new(Mutex::new(Ring::new(
            CLOCK_SAMPLE_RATE as usize * CAPTURE_SECONDS,
        )));
        let gain: SharedGain = Arc::new(std::sync::atomic::AtomicU32::new(1.0f32.to_bits()));
        let output = Self::open(device, &ring, &gain)?;
        let mut engine = Self {
            output: Mutex::new(output),
            listener: None,
            clips: HashMap::new(),
            voices: Vec::new(),
            sources: HashMap::new(),
            ring,
            gain,
            rendered: 0,
            next_id: 1,
            listener_at: None,
            paused: false,
            master_db: 0.0,
            muted: false,
            scratch: Vec::new(),
        };
        if let Ok(mut output) = engine.output.lock() {
            let listener = manager!(&mut *output, m => m.add_listener(Vec3::ZERO, Quat::IDENTITY));
            engine.listener = listener.ok().map(Mutex::new);
        }
        Some(engine)
    }

    fn open(device: bool, ring: &SharedRing, gain: &SharedGain) -> Option<Output> {
        #[cfg(feature = "device")]
        if device {
            match AudioManager::<kira::backend::cpal::CpalBackend>::new(settings(
                ring,
                gain,
                kira::backend::cpal::CpalBackendSettings::default(),
            )) {
                Ok(manager) => {
                    tracing::info!("오디오 장치 출력");
                    return Some(Output::Device(manager));
                }
                Err(error) => {
                    tracing::warn!(%error, "오디오 장치를 열 수 없어 게임 시간 구동으로 내려갑니다 (소리는 audio.capture로만)");
                }
            }
        }
        #[cfg(not(feature = "device"))]
        let _ = device;
        let renderer: SharedRenderer = Arc::new(Mutex::new(None));
        match AudioManager::<ClockBackend>::new(settings(ring, gain, Arc::clone(&renderer))) {
            Ok(manager) => Some(Output::Clock(manager, renderer)),
            Err(error) => {
                tracing::warn!(%error, "오디오 믹서를 만들 수 없습니다 (소리 없음)");
                None
            }
        }
    }

    /// 출력 이름: `"device"` 또는 `"clock"`.
    #[must_use]
    pub fn mode(&self) -> &'static str {
        match self.output.lock().as_deref() {
            #[cfg(feature = "device")]
            Ok(Output::Device(_)) => "device",
            _ => "clock",
        }
    }

    /// 녹음 탭에 들어오는 소리의 샘플레이트. 게임 시간 구동은 항상 [`CLOCK_SAMPLE_RATE`] (결정적),
    /// 장치 출력은 오디오 스레드가 알려 준 실제 레이트 (첫 블록 전에는 [`CLOCK_SAMPLE_RATE`]).
    #[must_use]
    pub fn sample_rate(&self) -> u32 {
        if self.mode() == "clock" {
            return CLOCK_SAMPLE_RATE;
        }
        self.ring
            .lock()
            .ok()
            .map(|r| r.sample_rate)
            .filter(|&r| r > 0)
            .unwrap_or(CLOCK_SAMPLE_RATE)
    }

    /// 재생 중인 소리 수.
    #[must_use]
    pub fn voice_count(&self) -> usize {
        self.voices.len()
    }

    /// 마스터 볼륨 (dB)과 음소거.
    #[must_use]
    pub fn master(&self) -> (f32, bool) {
        (self.master_db, self.muted)
    }

    /// 마스터 볼륨을 바꾼다.
    pub fn set_master(&mut self, db: f32, muted: bool) {
        self.master_db = db;
        self.muted = muted;
        let amplitude = if muted {
            0.0
        } else {
            Decibels(db).as_amplitude()
        };
        set_gain(&self.gain, amplitude);
    }

    fn clip(
        &mut self,
        server: &mut AssetServer,
        reference: &AssetRef,
    ) -> Result<StaticSoundData, String> {
        let id = server
            .resolve(reference)
            .ok_or_else(|| format!("소리 에셋을 찾을 수 없습니다: {}", reference.path))?;
        let entry = self.clips.entry(id).or_insert_with(|| {
            let (bytes, path) = server.read_bytes(id)?;
            StaticSoundData::from_cursor(Cursor::new(bytes))
                .map(|data| Clip { data })
                .map_err(|e| format!("{}: 소리를 읽을 수 없습니다: {e}", path.display()))
        });
        match entry {
            Ok(clip) => Ok(clip.data.clone()),
            Err(error) => Err(error.clone()),
        }
    }

    fn relative(&self, position: DVec3) -> Vec3 {
        let origin = self.listener_at.map_or(DVec3::ZERO, |(_, p)| p);
        (position - origin).as_vec3()
    }

    /// 소리 하나를 시작한다. 목소리 번호.
    pub(crate) fn start(
        &mut self,
        server: &mut AssetServer,
        request: &PlayRequest,
        entity: Option<Entity>,
        frame: u64,
    ) -> Result<u64, String> {
        let mut data = self
            .clip(server, &request.clip)?
            .volume(Decibels(request.volume_db))
            .playback_rate(PlaybackRate(f64::from(request.pitch.max(0.01))));
        if request.looping {
            data = data.loop_region(..);
        }
        let relative = request.position.map(|p| self.relative(p));
        let listener = self
            .listener
            .as_ref()
            .and_then(|l| l.lock().ok().map(|l| l.id()));
        let Ok(mut output) = self.output.lock() else {
            return Err("오디오 출력 잠금 실패".to_owned());
        };
        let (handle, track) = if let (Some(at), Some(listener)) = (relative, listener) {
            {
                let gain = falloff(at.length(), request.min_distance, request.max_distance);
                let builder = SpatialTrackBuilder::new()
                    .distances(SpatialTrackDistances {
                        min_distance: request.min_distance.max(0.01),
                        max_distance: request.max_distance.max(request.min_distance + 0.01),
                    })
                    .attenuation_function(None)
                    .volume(amplitude_db(gain))
                    .persist_until_sounds_finish(true);
                let mut track =
                    manager!(&mut *output, m => m.add_spatial_sub_track(listener, at, builder))
                        .map_err(|e| format!("공간 트랙: {e}"))?;
                let handle = track.play(data).map_err(|e| format!("재생: {e}"))?;
                (handle, Some(track))
            }
        } else {
            let handle =
                manager!(&mut *output, m => m.play(data)).map_err(|e| format!("재생: {e}"))?;
            (handle, None)
        };
        drop(output);
        let id = self.next_id;
        self.next_id += 1;
        self.voices.push(Voice {
            id,
            entity,
            clip: request.clip.path.clone(),
            handle,
            track,
            position: request.position,
            volume_db: request.volume_db,
            min_distance: request.min_distance,
            max_distance: request.max_distance,
            looping: request.looping,
            started_frame: frame,
        });
        Ok(id)
    }

    /// 게임 시간 구동: `elapsed`초까지 뽑는다 (장치 출력이면 아무것도 안 함).
    fn render_until(&mut self, elapsed: f64) {
        let Ok(output) = self.output.lock() else {
            return;
        };
        let renderer = match &*output {
            Output::Clock(_, renderer) => renderer,
            #[cfg(feature = "device")]
            Output::Device(_) => return,
        };
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "경과 시간(초) × 48000은 양수이고 u64 범위"
        )]
        let target = (elapsed * f64::from(CLOCK_SAMPLE_RATE)).round().max(0.0) as u64;
        let frames = usize::try_from(target.saturating_sub(self.rendered)).unwrap_or(0);
        if frames == 0 {
            return;
        }
        let Ok(mut slot) = renderer.lock() else {
            return;
        };
        let Some(renderer) = slot.as_mut() else {
            return;
        };
        self.scratch.resize(frames * 2, 0.0);
        renderer.on_start_processing();
        renderer.process(&mut self.scratch, 2);
        self.rendered = target;
    }
}

/// 거리 감쇠 (진폭): 최소 거리 안 1, 최대 거리 밖 0, 사이는 직선 (UE Attenuation `Linear`).
#[must_use]
pub fn falloff(distance: f32, min: f32, max: f32) -> f32 {
    let max = max.max(min + 0.01);
    (1.0 - (distance - min) / (max - min)).clamp(0.0, 1.0)
}

fn amplitude_db(amplitude: f32) -> Decibels {
    if amplitude <= 0.001 {
        Decibels::SILENCE
    } else {
        Decibels(20.0 * amplitude.log10())
    }
}

fn source_request(source: &AudioSource, position: Option<DVec3>) -> PlayRequest {
    PlayRequest {
        clip: source.clip.clone(),
        position: if source.spatial { position } else { None },
        volume_db: source.volume_db,
        pitch: source.pitch,
        looping: source.looping,
        min_distance: source.min_distance,
        max_distance: source.max_distance,
    }
}

/// `Last`: 리스너·소스 위치 갱신, 새·바뀐·사라진 `AudioSource`, `Audio` 한 번 재생 요청, 끝난 소리 정리, 게임 시간 구동.
#[expect(
    clippy::too_many_lines,
    reason = "한 프레임의 오디오 갱신을 순서대로 한곳에"
)]
pub fn audio_update(world: &mut World) {
    let Some(mut engine) = world.remove_resource::<AudioEngine>() else {
        return;
    };
    let Some(mut server) = world.remove_resource::<AssetServer>() else {
        world.insert_resource(engine);
        return;
    };
    let (frame, elapsed, paused) =
        world
            .resource::<engine_time::Time>()
            .map_or((0, 0.0, false), |t| {
                (
                    t.frame(),
                    t.elapsed_secs(),
                    t.is_paused() && t.pending_steps() == 0,
                )
            });
    // 핫 리로드: 바뀐 클립은 캐시에서 빼고, 그 클립을 쓰는 소스는 다시 시작한다
    let changed = server.take_changed("audio");
    if !changed.is_empty() {
        for id in &changed {
            engine.clips.remove(id);
            if let Some(entry) = server.entry(*id) {
                let path = entry.path.clone();
                tracing::info!(%path, "소리 다시 읽음");
                engine.sources.retain(|_, s| s.clip.path != path);
                for voice in &mut engine.voices {
                    if voice.entity.is_some() && voice.clip == path {
                        voice.handle.stop(Tween::default());
                    }
                }
            }
        }
    }
    // 리스너: 첫 `AudioListener` (없으면 원점)
    let listener = world
        .query::<(engine_ecs::Entity, &AudioListener, &GlobalTransform)>()
        .next()
        .map(|(e, _, g)| (e, g.translation, g.rotation));
    engine.listener_at = listener.map(|(e, p, _)| (e, p));
    if let (Some(handle), Some((_, _, rotation))) = (&engine.listener, listener)
        && let Ok(mut handle) = handle.lock()
    {
        handle.set_position(Vec3::ZERO, Tween::default());
        handle.set_orientation(rotation, Tween::default());
    }
    // 소스: 엔티티 번호순
    let mut sources: Vec<(Entity, AudioSource, Option<DVec3>)> = world
        .query::<(Entity, &AudioSource)>()
        .map(|(e, s)| (e, s.clone()))
        .collect::<Vec<_>>()
        .into_iter()
        .map(|(e, s)| {
            let at = world.get::<GlobalTransform>(e).map(|g| g.translation);
            (e, s, at)
        })
        .collect();
    sources.sort_by_key(|(e, ..)| e.to_bits());
    let live: std::collections::HashSet<u64> = sources.iter().map(|(e, ..)| e.to_bits()).collect();
    // 사라진 소스 → 멈춤
    engine.sources.retain(|key, _| live.contains(key));
    for voice in &mut engine.voices {
        if let Some(entity) = voice.entity
            && !live.contains(&entity.to_bits())
        {
            voice.handle.stop(Tween::default());
        }
    }
    for (entity, source, at) in &sources {
        let key = entity.to_bits();
        let known = engine.sources.get(&key);
        if known == Some(source) {
            continue;
        }
        // 새로 생겼거나 설정이 바뀜 → (있으면 멈추고) 다시 시작
        for voice in &mut engine.voices {
            if voice.entity == Some(*entity) {
                voice.handle.stop(Tween::default());
                voice.entity = None;
            }
        }
        engine.sources.insert(key, source.clone());
        if source.autoplay {
            let request = source_request(source, *at);
            if let Err(error) = engine.start(&mut server, &request, Some(*entity), frame) {
                tracing::warn!(entity = %entity, %error, "소리를 재생할 수 없습니다");
            }
        }
    }
    // 한 번 재생 요청
    let requests = world
        .resource_mut::<Audio>()
        .map_or_else(Vec::new, |a| std::mem::take(&mut a.queue));
    for request in &requests {
        if let Err(error) = engine.start(&mut server, request, None, frame) {
            tracing::warn!(%error, "소리를 재생할 수 없습니다");
        }
    }
    // 위치 갱신 (리스너 기준 상대 좌표)
    let positions: HashMap<u64, DVec3> = sources
        .iter()
        .filter_map(|(e, s, at)| s.spatial.then_some((e.to_bits(), (*at)?)))
        .collect();
    let origin = engine.listener_at.map_or(DVec3::ZERO, |(_, p)| p);
    for voice in &mut engine.voices {
        if let Some(entity) = voice.entity
            && let Some(at) = positions.get(&entity.to_bits())
        {
            voice.position = Some(*at);
        }
        if let (Some(track), Some(at)) = (&mut voice.track, voice.position) {
            let relative = (at - origin).as_vec3();
            track.set_position(relative, Tween::default());
            let gain = falloff(relative.length(), voice.min_distance, voice.max_distance);
            track.set_volume(amplitude_db(gain), Tween::default());
        }
    }
    // 일시정지: 소리도 멈춘다 (장치 출력. 게임 시간 구동은 시간이 멈추면 저절로 멈춤)
    if engine.mode() == "device" && paused != engine.paused {
        engine.paused = paused;
        for voice in &mut engine.voices {
            if paused {
                voice.handle.pause(Tween::default());
            } else {
                voice.handle.resume(Tween::default());
            }
        }
    }
    engine.render_until(elapsed);
    engine
        .voices
        .retain(|v| v.handle.state() != PlaybackState::Stopped);
    let settings = world.resource::<AudioSettings>().copied();
    if let Some(settings) = settings
        && (settings.master_db, settings.muted) != engine.master()
    {
        engine.set_master(settings.master_db, settings.muted);
    }
    world.insert_resource(server);
    world.insert_resource(engine);
}
