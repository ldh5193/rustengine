//! kira 믹서와 출력(장치·게임 시간 구동), 재생 중인 소리 관리, 프레임 시스템.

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
    MainTrackBuilder, SpatialTrackBuilder, SpatialTrackDistances, SpatialTrackHandle, TrackBuilder,
    TrackHandle,
};
use kira::{AudioManager, AudioManagerSettings, Capacities, Decibels, PlaybackRate, Tween};

use crate::AudioError;
use crate::tap::{Ring, SharedGain, SharedRing, TapBuilder, set_gain};
use crate::{
    Audio, AudioBuses, AudioListener, AudioSettings, AudioSource, DEFAULT_BUS, PlayRequest,
};

/// 게임 시간 구동 출력의 샘플레이트.
pub const CLOCK_SAMPLE_RATE: u32 = 48_000;
/// 링 버퍼 길이 (초).
pub const CAPTURE_SECONDS: usize = 10;

type SharedRenderer = Arc<Mutex<Option<Renderer>>>;

/// 게임 시간 구동 백엔드 (게임 쪽이 프레임마다 뽑는다).
pub struct ClockBackend {
    renderer: SharedRenderer,
}

impl Backend for ClockBackend {
    type Settings = SharedRenderer;
    type Error = AudioError;

    fn setup(settings: Self::Settings, _buffer: usize) -> Result<(Self, u32), Self::Error> {
        Ok((Self { renderer: settings }, CLOCK_SAMPLE_RATE))
    }

    fn start(&mut self, renderer: Renderer) -> Result<(), Self::Error> {
        let mut slot = self.renderer.lock().map_err(|_| AudioError::RendererLock)?;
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
    pub entity: Option<Entity>,
    pub clip: String,
    pub handle: StaticSoundHandle,
    pub track: Option<SpatialTrackHandle>,
    pub position: Option<DVec3>,
    pub volume_db: f32,
    pub min_distance: f32,
    pub max_distance: f32,
    pub looping: bool,
    pub started_frame: u64,
    pub bus: String,
}

/// 버스 트랙과 지금 걸어 둔 크기.
pub(crate) struct BusTrack {
    handle: TrackHandle,
    /// 마지막으로 정한 실제 크기 (dB, 덕킹 포함, 음소거 = -∞)
    pub applied: Option<f32>,
    /// 덕킹 중
    pub ducked: bool,
}

struct Clip {
    data: StaticSoundData,
}

/// 오디오 리소스: 믹서·클립 캐시·목소리·녹음 탭.
pub struct AudioEngine {
    output: Mutex<Output>,
    listener: Option<Mutex<ListenerHandle>>,
    clips: HashMap<AssetId, Result<Clip, AudioError>>,
    pub(crate) voices: Vec<Voice>,
    pub(crate) buses: HashMap<String, BusTrack>,
    sources: HashMap<u64, AudioSource>,
    pub(crate) ring: SharedRing,
    gain: SharedGain,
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
            buses: HashMap::new(),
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

    fn open(
        #[cfg_attr(
            not(feature = "device"),
            expect(unused_variables, reason = "장치 출력이 없는 빌드")
        )]
        device: bool,
        ring: &SharedRing,
        gain: &SharedGain,
    ) -> Option<Output> {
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

    /// 녹음 탭에 들어오는 소리의 샘플레이트 (게임 시간 구동은 항상 [`CLOCK_SAMPLE_RATE`]).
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
    ) -> Result<StaticSoundData, AudioError> {
        let id = server
            .resolve(reference)
            .ok_or_else(|| AudioError::NotFound(reference.path.clone()))?;
        let entry = self.clips.entry(id).or_insert_with(|| {
            let (bytes, path) = server
                .read_bytes(id)
                .map_err(|e| AudioError::Read(e.to_string()))?;
            StaticSoundData::from_cursor(Cursor::new(bytes))
                .map(|data| Clip { data })
                .map_err(|e| AudioError::Decode {
                    path,
                    message: e.to_string(),
                })
        });
        match entry {
            Ok(clip) => Ok(clip.data.clone()),
            Err(error) => Err(error.clone()),
        }
    }

    /// 버스 트랙 (없으면 만든다).
    fn bus_track(&mut self, name: &str) -> Result<&mut TrackHandle, AudioError> {
        if !self.buses.contains_key(name) {
            let Ok(mut output) = self.output.lock() else {
                return Err(AudioError::OutputLock);
            };
            let builder = TrackBuilder::new()
                .sound_capacity(256)
                .sub_track_capacity(256);
            let handle = manager!(&mut *output, m => m.add_sub_track(builder))
                .map_err(|e| AudioError::BusTrack(e.to_string()))?;
            drop(output);
            self.buses.insert(
                name.to_owned(),
                BusTrack {
                    handle,
                    applied: None,
                    ducked: false,
                },
            );
        }
        self.buses
            .get_mut(name)
            .map(|b| &mut b.handle)
            .ok_or(AudioError::NoBusTrack)
    }

    /// 버스 크기·음소거·덕킹을 트랙에 반영한다.
    fn apply_buses(&mut self, buses: &AudioBuses) {
        for bus in &buses.buses {
            let ducked = bus.duck.as_ref().is_some_and(|d| {
                self.voices
                    .iter()
                    .any(|v| v.bus == d.trigger && v.handle.state() != PlaybackState::Stopped)
            });
            let target = if bus.muted {
                f32::NEG_INFINITY
            } else {
                bus.volume_db
                    + if ducked {
                        bus.duck.as_ref().map_or(0.0, |d| d.db)
                    } else {
                        0.0
                    }
            };
            if self.bus_track(&bus.name).is_err() {
                continue;
            }
            let Some(track) = self.buses.get_mut(&bus.name) else {
                continue;
            };
            if track.applied == Some(target) {
                continue;
            }
            let seconds = match (&bus.duck, ducked != track.ducked) {
                (Some(d), true) if ducked => d.attack,
                (Some(d), true) => d.release,
                _ => bus.fade,
            };
            let tween = Tween {
                duration: std::time::Duration::from_secs_f32(seconds.max(0.0)),
                ..Tween::default()
            };
            let volume = if target.is_finite() {
                Decibels(target)
            } else {
                Decibels::SILENCE
            };
            track.handle.set_volume(volume, tween);
            track.applied = Some(target);
            track.ducked = ducked;
        }
    }

    fn relative(&self, position: DVec3) -> Vec3 {
        let origin = self.listener_at.map_or(DVec3::ZERO, |(_, p)| p);
        (position - origin).as_vec3()
    }

    /// 소리 하나를 시작하고 목소리 번호를 돌려준다.
    pub(crate) fn start(
        &mut self,
        server: &mut AssetServer,
        request: &PlayRequest,
        entity: Option<Entity>,
        frame: u64,
    ) -> Result<u64, AudioError> {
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
        let bus = if request.bus.is_empty() {
            DEFAULT_BUS.to_owned()
        } else {
            request.bus.clone()
        };
        let bus_track = self.bus_track(&bus)?;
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
                let mut track = bus_track
                    .add_spatial_sub_track(listener, at, builder)
                    .map_err(|e| AudioError::SpatialTrack(e.to_string()))?;
                let handle = track
                    .play(data)
                    .map_err(|e| AudioError::Play(e.to_string()))?;
                (handle, Some(track))
            }
        } else {
            let handle = bus_track
                .play(data)
                .map_err(|e| AudioError::Play(e.to_string()))?;
            (handle, None)
        };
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
            bus,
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

/// 거리 감쇠 (진폭): 최소 거리 안 1, 최대 거리 밖 0, 사이는 직선.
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
        bus: source.bus.clone(),
    }
}

/// 이번 프레임의 소리 소스: 엔티티 번호순.
type Sources = [(Entity, AudioSource, Option<DVec3>)];

fn find_source(sources: &Sources, key: u64) -> Option<&(Entity, AudioSource, Option<DVec3>)> {
    sources
        .binary_search_by_key(&key, |(e, ..)| e.to_bits())
        .ok()
        .map(|i| &sources[i])
}

impl AudioEngine {
    /// 바뀐 소리 파일을 버리고, 그 파일을 쓰던 소스의 소리를 멈춘다.
    fn reload_changed(&mut self, server: &AssetServer, changed: &[AssetId]) {
        for id in changed {
            self.clips.remove(id);
            if let Some(entry) = server.entry(*id) {
                let path = entry.path.clone();
                tracing::info!(%path, "소리 다시 읽음");
                self.sources.retain(|_, s| s.clip.path != path);
                for voice in &mut self.voices {
                    if voice.entity.is_some() && voice.clip == path {
                        voice.handle.stop(Tween::default());
                    }
                }
            }
        }
    }

    /// 리스너 위치를 기억하고 방향을 맞춘다.
    fn place_listener(&mut self, world: &mut World) {
        let listener = world
            .query::<(engine_ecs::Entity, &AudioListener, &GlobalTransform)>()
            .next()
            .map(|(e, _, g)| (e, g.translation, g.rotation));
        self.listener_at = listener.map(|(e, p, _)| (e, p));
        if let (Some(handle), Some((_, _, rotation))) = (&self.listener, listener)
            && let Ok(mut handle) = handle.lock()
        {
            handle.set_position(Vec3::ZERO, Tween::default());
            handle.set_orientation(rotation, Tween::default());
        }
    }

    /// 사라진 소스의 소리를 멈추고, 새로 생기거나 바뀐 소스는 다시 시작한다.
    fn sync_sources(&mut self, server: &mut AssetServer, sources: &Sources, frame: u64) {
        self.sources
            .retain(|key, _| find_source(sources, *key).is_some());
        for voice in &mut self.voices {
            if let Some(entity) = voice.entity
                && find_source(sources, entity.to_bits()).is_none()
            {
                voice.handle.stop(Tween::default());
            }
        }
        for (entity, source, at) in sources {
            let key = entity.to_bits();
            let known = self.sources.get(&key);
            if known == Some(source) {
                continue;
            }
            for voice in &mut self.voices {
                if voice.entity == Some(*entity) {
                    voice.handle.stop(Tween::default());
                    voice.entity = None;
                }
            }
            self.sources.insert(key, source.clone());
            if source.autoplay {
                let request = source_request(source, *at);
                if let Err(error) = self.start(server, &request, Some(*entity), frame) {
                    tracing::warn!(entity = %entity, %error, "소리를 재생할 수 없습니다");
                }
            }
        }
    }

    /// 공간 음향 소리를 소스 위치로 옮기고 리스너와의 거리로 크기를 정한다.
    fn place_voices(&mut self, sources: &Sources) {
        let origin = self.listener_at.map_or(DVec3::ZERO, |(_, p)| p);
        for voice in &mut self.voices {
            if let Some(entity) = voice.entity
                && let Some((_, source, Some(at))) = find_source(sources, entity.to_bits())
                && source.spatial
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
    }

    /// 장치 출력일 때 시간 정지에 맞춰 소리를 멈추거나 잇는다 (게임 시간 구동은 시간이 멈추면 저절로 멈춘다).
    fn follow_pause(&mut self, paused: bool) {
        if self.mode() != "device" || paused == self.paused {
            return;
        }
        self.paused = paused;
        for voice in &mut self.voices {
            if paused {
                voice.handle.pause(Tween::default());
            } else {
                voice.handle.resume(Tween::default());
            }
        }
    }
}

/// `Last`: 리스너·소스 갱신, 한 번 재생 요청, 끝난 소리 정리, 게임 시간 구동.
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
    let changed = server.take_changed("audio");
    engine.reload_changed(&server, &changed);
    engine.place_listener(world);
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
    engine.sync_sources(&mut server, &sources, frame);
    let requests = world
        .resource_mut::<Audio>()
        .map_or_else(Vec::new, |a| std::mem::take(&mut a.queue));
    for request in &requests {
        if let Err(error) = engine.start(&mut server, request, None, frame) {
            tracing::warn!(%error, "소리를 재생할 수 없습니다");
        }
    }
    engine.place_voices(&sources);
    engine.follow_pause(paused);
    if let Some(buses) = world.resource::<AudioBuses>() {
        engine.apply_buses(buses);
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
