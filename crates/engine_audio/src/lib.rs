//! 오디오: `kira` 믹서, 효과음·반복음, 3D 공간 음향, 녹음 탭.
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

pub use commands::{AudioBusCommand, AudioCapture, AudioPlay, AudioStatus, AudioVolume};
pub use mixer::{AudioEngine, CAPTURE_SECONDS, CLOCK_SAMPLE_RATE, audio_update};

/// 엔티티에 붙은 소리. 생기면 재생, 바뀌면 다시 시작, 엔티티가 사라지면 멈춘다.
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
    /// 믹서 버스 (`AudioBuses`, 비면 "sfx")
    pub bus: String,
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
            bus: String::new(),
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

    /// 버스를 정한다.
    #[must_use]
    pub fn on_bus(mut self, bus: &str) -> Self {
        bus.clone_into(&mut self.bus);
        self
    }
}

/// 듣는 위치 (보통 카메라). 없으면 원점.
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
    /// 믹서 버스 (비면 "sfx")
    pub bus: String,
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
            bus: String::new(),
        }
    }
}

/// 한 번 재생 리소스. 요청은 프레임 끝(`Last`)에 처리된다.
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

    /// 버스를 정해 위치 없이 한 번 재생 (`"ui"`, `"music"` ..).
    pub fn play_on(&mut self, bus: &str, clip: &str) {
        self.queue.push(PlayRequest {
            bus: bus.to_owned(),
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

/// 버스를 정하지 않은 소리가 가는 버스.
pub const DEFAULT_BUS: &str = "sfx";

/// 다른 버스에서 소리가 나는 동안 이 버스를 줄인다 (대사·효과음 때 음악 낮추기).
#[derive(Debug, Clone, PartialEq)]
pub struct Ducking {
    /// 이 버스에 소리가 있으면 줄인다
    pub trigger: String,
    /// 줄일 양 (dB, 음수)
    pub db: f32,
    /// 줄어드는 시간 (초)
    pub attack: f32,
    /// 돌아오는 시간 (초)
    pub release: f32,
}

impl Ducking {
    /// `trigger` 버스에 소리가 있는 동안 `db`만큼 줄인다 (0.05초에 줄고 0.4초에 돌아옴).
    #[must_use]
    pub fn by(trigger: &str, db: f32) -> Self {
        Self {
            trigger: trigger.to_owned(),
            db,
            attack: 0.05,
            release: 0.4,
        }
    }
}

/// 믹서 버스 하나: 이 버스로 보낸 소리 전체의 크기.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioBus {
    /// 이름 (`AudioSource.bus`, `PlayRequest.bus`)
    pub name: String,
    /// 크기 (dB)
    pub volume_db: f32,
    /// 음소거
    pub muted: bool,
    /// 크기가 바뀔 때 걸리는 시간 (초, 0 = 바로)
    pub fade: f32,
    /// 덕킹
    pub duck: Option<Ducking>,
}

impl AudioBus {
    /// 0 dB 버스.
    #[must_use]
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            volume_db: 0.0,
            muted: false,
            fade: 0.0,
            duck: None,
        }
    }
}

/// 믹서 버스 목록 리소스 (기본 music·sfx·ui). 마스터는 `AudioSettings`.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioBuses {
    /// 버스들
    pub buses: Vec<AudioBus>,
}

impl Default for AudioBuses {
    fn default() -> Self {
        Self {
            buses: ["music", DEFAULT_BUS, "ui"].map(AudioBus::new).to_vec(),
        }
    }
}

impl AudioBuses {
    /// 이름의 버스 (없으면 0 dB로 만든다).
    pub fn bus(&mut self, name: &str) -> &mut AudioBus {
        let index = if let Some(i) = self.buses.iter().position(|b| b.name == name) {
            i
        } else {
            self.buses.push(AudioBus::new(name));
            self.buses.len() - 1
        };
        &mut self.buses[index]
    }

    /// 버스 크기를 `seconds`초에 걸쳐 바꾼다.
    pub fn fade_to(&mut self, name: &str, db: f32, seconds: f32) {
        let bus = self.bus(name);
        bus.volume_db = db;
        bus.fade = seconds.max(0.0);
    }
}

/// 오디오 기능: 컴포넌트·믹서·`audio.*` 명령 등록. 창 모드면 장치, 헤드리스면 게임 시간 구동.
#[derive(Debug, Clone, Copy, Default)]
pub struct AudioPlugin;

impl Plugin for AudioPlugin {
    fn build(&self, app: &mut App) {
        let headless = app.world().resource::<AppArgs>().is_none_or(|a| a.headless);
        app.register_component::<AudioSource>()
            .register_component::<AudioListener>()
            .insert_resource(Audio::default())
            .insert_resource(AudioSettings::default())
            .insert_resource(AudioBuses::default())
            .add_systems(Stage::Last, audio_update)
            .register_command::<AudioStatus>()
            .register_command::<AudioPlay>()
            .register_command::<AudioCapture>()
            .register_command::<AudioVolume>()
            .register_command::<AudioBusCommand>();
        if let Some(engine) = AudioEngine::new(!headless) {
            tracing::info!(mode = engine.mode(), "오디오");
            app.insert_resource(engine);
        }
        #[cfg(feature = "script")]
        script::install(app);
    }
}
