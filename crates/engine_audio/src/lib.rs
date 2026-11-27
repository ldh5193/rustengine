//! 오디오 (M11, 계획 `docs/plans/physics3d-audio.md`): `kira` 믹서, 효과음·반복음, 3D 공간 음향, 녹음 탭.
//!
//! ```ignore
//! // 한 번 재생 (UE PlaySound2D / PlaySoundAtLocation)
//! fn shoot(mut audio: ResMut<Audio>) { audio.play("audio/shot.wav"); }
//! fn hit(mut audio: ResMut<Audio>, at: DVec3) { audio.play_at("audio/hit.wav", at, -6.0); }
//!
//! // 엔티티에 붙은 소리 (UE Audio 컴포넌트): 생기면 재생, 지우면 멈춤, 위치를 따라간다
//! world.spawn((Transform::from_xyz(3.0, 1.0, 0.0), AudioSource::looping("audio/hum.wav")));
//! world.spawn((Camera3d::default(), AudioListener, Transform::default()));   // 귀 = 카메라
//! ```
//!
//! | 이 엔진 | UE 대응 |
//! |---|---|
//! | [`AudioSource`] (`looping`, `spatial`, 최소·최대 거리) | Audio 컴포넌트 + Attenuation |
//! | [`AudioListener`] | 플레이어 컨트롤러의 오디오 리스너 |
//! | [`Audio::play`] / [`Audio::play_at`] | `PlaySound2D` / `PlaySoundAtLocation` |
//! | [`AudioSettings`] `master_db`·`muted` | Sound Class 마스터 볼륨 |
//! | `audio.status` / `audio.capture` | `au.Debug.Sounds` / Audio Insights |
//!
//! 출력: 창 모드는 오디오 장치, 헤드리스는 **게임 시간 구동**(프레임마다 경과 시간만큼 직접 믹싱 — 결정적).
//! 어느 쪽이든 메인 트랙 끝의 탭이 최근 10초를 남겨 `audio.capture`가 WAV와 채널별 크기로 돌려준다.

mod commands;
mod mixer;
#[cfg(feature = "script")]
mod script;
pub mod tap;
#[cfg(test)]
mod tests;

use engine_app::{App, AppArgs, Plugin, Stage};
use engine_asset::AssetRef;
use engine_command::CommandAppExt;
use engine_ecs::Component;
use engine_reflect::Reflect;
use engine_scene::SceneAppExt;
use glam::DVec3;

pub use commands::{AudioCapture, AudioPlay, AudioStatus, AudioVolume};
pub use mixer::{AudioEngine, CAPTURE_SECONDS, CLOCK_SAMPLE_RATE, audio_update};

/// 엔티티에 붙은 소리. 생기면 재생하고(`autoplay`), 컴포넌트가 바뀌면 다시 시작하고, 엔티티가 사라지면 멈춘다.
/// `spatial`이면 `GlobalTransform` 위치에서 들리고, 리스너와의 거리·방향으로 크기·좌우가 정해진다.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct AudioSource {
    /// 소리 파일 (`.wav`, `.ogg`)
    pub clip: AssetRef,
    /// 크기 (dB, 0 = 원래 크기, -6 = 절반쯤)
    pub volume_db: f32,
    /// 재생 속도 (1 = 원래, 2 = 한 옥타브 위)
    pub pitch: f32,
    /// 반복
    pub looping: bool,
    /// 생기면 바로 재생
    pub autoplay: bool,
    /// 3D 위치 음향 (끄면 화면 어디서나 같은 크기)
    pub spatial: bool,
    /// 이 거리 안에서는 최대 크기 (m)
    pub min_distance: f32,
    /// 이 거리 밖에서는 들리지 않음 (m)
    pub max_distance: f32,
}

impl Default for AudioSource {
    fn default() -> Self {
        Self {
            clip: AssetRef::default(),
            volume_db: 0.0,
            pitch: 1.0,
            looping: false,
            autoplay: true,
            spatial: true,
            min_distance: 1.0,
            max_distance: 30.0,
        }
    }
}

impl AudioSource {
    /// 한 번 재생하는 소리.
    #[must_use]
    pub fn once(clip: &str) -> Self {
        Self {
            clip: AssetRef::path(clip),
            ..Self::default()
        }
    }

    /// 반복하는 소리.
    #[must_use]
    pub fn looping(clip: &str) -> Self {
        Self {
            clip: AssetRef::path(clip),
            looping: true,
            ..Self::default()
        }
    }

    /// 크기(dB)를 정한다.
    #[must_use]
    pub fn volume(mut self, db: f32) -> Self {
        self.volume_db = db;
        self
    }

    /// 거리 범위(m)를 정한다.
    #[must_use]
    pub fn distances(mut self, min: f32, max: f32) -> Self {
        self.min_distance = min;
        self.max_distance = max;
        self
    }
}

/// 듣는 위치 (보통 카메라). 여럿이면 첫 엔티티. 없으면 원점에서 듣는다.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct AudioListener;

/// 한 번 재생 요청.
#[derive(Debug, Clone, PartialEq)]
pub struct PlayRequest {
    /// 소리 파일
    pub clip: AssetRef,
    /// 월드 위치 (없으면 2D: 좌우 가운데)
    pub position: Option<DVec3>,
    /// 크기 (dB)
    pub volume_db: f32,
    /// 재생 속도
    pub pitch: f32,
    /// 반복
    pub looping: bool,
    /// 최대 크기 거리 (m)
    pub min_distance: f32,
    /// 들리는 최대 거리 (m)
    pub max_distance: f32,
}

impl PlayRequest {
    /// 기본 설정의 요청.
    #[must_use]
    pub fn new(clip: &str) -> Self {
        let defaults = AudioSource::default();
        Self {
            clip: AssetRef::path(clip),
            position: None,
            volume_db: 0.0,
            pitch: 1.0,
            looping: false,
            min_distance: defaults.min_distance,
            max_distance: defaults.max_distance,
        }
    }
}

/// 한 번 재생 리소스 (UE `UGameplayStatics::PlaySound*`). 요청은 프레임 끝(`Last`)에 처리된다.
#[derive(Debug, Default)]
pub struct Audio {
    queue: Vec<PlayRequest>,
}

impl Audio {
    /// 위치 없이 한 번 재생 (UI·2D 게임).
    pub fn play(&mut self, clip: &str) {
        self.queue.push(PlayRequest::new(clip));
    }

    /// 월드 위치에서 한 번 재생 (3D 공간 음향). `volume_db`는 0이 원래 크기.
    pub fn play_at(&mut self, clip: &str, position: DVec3, volume_db: f32) {
        self.queue.push(PlayRequest {
            position: Some(position),
            volume_db,
            ..PlayRequest::new(clip)
        });
    }

    /// 설정을 모두 정해 재생.
    pub fn play_with(&mut self, request: PlayRequest) {
        self.queue.push(request);
    }

    /// 이번 프레임에 쌓인 요청 수.
    #[must_use]
    pub fn pending(&self) -> usize {
        self.queue.len()
    }
}

/// 마스터 볼륨 (게임·`audio.volume`이 바꾼다).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct AudioSettings {
    /// 마스터 크기 (dB)
    pub master_db: f32,
    /// 음소거
    pub muted: bool,
}

/// 오디오 기능: 컴포넌트 등록, 믹서, `audio.*` 명령, (스크립트가 있으면) Luau `audio.play`.
///
/// 창 모드(`device` 기능)면 오디오 장치, 헤드리스면 게임 시간 구동.
#[derive(Debug, Clone, Copy, Default)]
pub struct AudioPlugin;

impl Plugin for AudioPlugin {
    fn build(&self, app: &mut App) {
        let headless = app.world().resource::<AppArgs>().is_none_or(|a| a.headless);
        app.register_component::<AudioSource>()
            .register_component::<AudioListener>()
            .insert_resource(Audio::default())
            .insert_resource(AudioSettings::default())
            .add_systems(Stage::Last, audio_update)
            .register_command::<AudioStatus>()
            .register_command::<AudioPlay>()
            .register_command::<AudioCapture>()
            .register_command::<AudioVolume>();
        if let Some(engine) = AudioEngine::new(!headless) {
            tracing::info!(mode = engine.mode(), "오디오");
            app.insert_resource(engine);
        }
        #[cfg(feature = "script")]
        script::install(app);
    }
}
