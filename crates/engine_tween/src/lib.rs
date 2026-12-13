//! 트윈: 컴포넌트 필드를 이징 곡선으로 바꾼다. 반복·왕복·지연·상대값, 끝 이벤트, `tween.*` 명령.

mod commands;
mod ease;
#[cfg(feature = "script")]
mod script;
mod target;

use engine_app::{App, Plugin, Stage};
use engine_command::CommandAppExt;
use engine_ecs::{Component, Entity, ResMut, World};
use engine_reflect::Reflect;
use engine_scene::SceneAppExt;
use engine_time::Time;

pub use commands::{TweenPlay, TweenStatus, TweenStop};
pub use ease::Ease;
pub use target::{Target, TargetError};

/// 필드 하나를 `from` → `to`로 바꾸는 트랙.
#[derive(Reflect, Debug, Clone, PartialEq)]
#[reflect(default)]
pub struct TweenTrack {
    /// 이름 (끝 이벤트·멈추기에 쓴다)
    pub name: String,
    /// 대상 경로: `Transform.translation`(.x/.y/.z), `Transform.scale`, `Transform.angle`(z 회전, 도), `Sprite.color`(.r/.g/.b/.a), `Sprite.size`, 또는 등록된 컴포넌트의 수 필드 (`Player.speed`)
    pub path: String,
    /// 시작 값 (없으면 트랙이 시작할 때의 값)
    pub from: Option<Vec<f64>>,
    /// 끝 값
    pub to: Vec<f64>,
    /// `true`면 `to`는 시작 값에 더할 양
    pub relative: bool,
    /// 한 번 가는 시간 (초)
    pub duration: f32,
    /// 시작 전 기다림 (초)
    pub delay: f32,
    /// 곡선
    pub ease: Ease,
    /// 추가 반복 횟수 (0 = 한 번, -1 = 무한)
    pub repeat: i32,
    /// 반복할 때 거꾸로 돌아온다
    pub yoyo: bool,
    /// 실행 중 상태 (저장하지 않음)
    #[reflect(skip)]
    pub cache: TrackCache,
}

impl Default for TweenTrack {
    fn default() -> Self {
        Self {
            name: String::new(),
            path: String::new(),
            from: None,
            to: Vec::new(),
            relative: false,
            duration: 0.3,
            delay: 0.0,
            ease: Ease::OutQuad,
            repeat: 0,
            yoyo: false,
            cache: TrackCache::default(),
        }
    }
}

/// `TweenTrack`의 실행 중 상태.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TrackCache {
    time: f32,
    target: Option<Target>,
    start: Option<Vec<f64>>,
    end: Vec<f64>,
    done: bool,
    error: Option<String>,
}

impl TweenTrack {
    /// `path`를 `duration`초 동안 `to`로.
    #[must_use]
    pub fn to(path: impl Into<String>, to: impl Into<Vec<f64>>, duration: f32) -> Self {
        Self {
            path: path.into(),
            to: to.into(),
            duration,
            ..Self::default()
        }
    }

    /// 시작 값을 정한다.
    #[must_use]
    pub fn from(mut self, from: impl Into<Vec<f64>>) -> Self {
        self.from = Some(from.into());
        self
    }

    /// 곡선을 정한다.
    #[must_use]
    pub fn ease(mut self, ease: Ease) -> Self {
        self.ease = ease;
        self
    }

    /// 지연을 정한다.
    #[must_use]
    pub fn delay(mut self, seconds: f32) -> Self {
        self.delay = seconds;
        self
    }

    /// 추가 반복 횟수 (-1 = 무한).
    #[must_use]
    pub fn repeat(mut self, times: i32) -> Self {
        self.repeat = times;
        self
    }

    /// 왕복으로 반복한다.
    #[must_use]
    pub fn yoyo(mut self) -> Self {
        self.yoyo = true;
        self
    }

    /// `to`를 시작 값에 더할 양으로 본다.
    #[must_use]
    pub fn relative(mut self) -> Self {
        self.relative = true;
        self
    }

    /// 이름을 정한다.
    #[must_use]
    pub fn named(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }

    /// 끝났는지.
    #[must_use]
    pub fn finished(&self) -> bool {
        self.cache.done
    }

    /// 경로 오류 (있으면).
    #[must_use]
    pub fn error(&self) -> Option<&str> {
        self.cache.error.as_deref()
    }

    /// 지금 진행 비율 0~1 (반복 전체 기준이 아니라 이번 회차).
    #[must_use]
    pub fn progress(&self) -> f32 {
        let (_, local, _) = self.phase();
        local
    }

    /// (끝났는지, 이번 회차 진행 0~1, 거꾸로인지).
    fn phase(&self) -> (bool, f32, bool) {
        let t = (self.cache.time - self.delay).max(0.0);
        let d = self.duration.max(1e-6);
        let cycles = if self.repeat < 0 {
            f32::INFINITY
        } else {
            #[expect(
                clippy::cast_precision_loss,
                reason = "반복 횟수는 f32가 정확히 담는 작은 정수"
            )]
            let n = self.repeat as f32 + 1.0;
            n
        };
        if t >= d * cycles {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "cycles는 1 이상의 유한한 정수 값"
            )]
            let last = (cycles - 1.0) as u32;
            return (true, 1.0, self.yoyo && last % 2 == 1);
        }
        let cycle = (t / d).floor();
        let local = (t - cycle * d) / d;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "t·d가 0 이상이라 내림한 회차도 0 이상"
        )]
        let odd = (cycle as u64) % 2 == 1;
        (false, local, self.yoyo && odd)
    }

    /// 지금 값 (시작 값을 알아야 한다).
    fn value(&self) -> Option<Vec<f64>> {
        let start = self.cache.start.as_ref()?;
        let (_, local, backward) = self.phase();
        let k = f64::from(self.ease.apply(if backward { 1.0 - local } else { local }));
        Some(
            start
                .iter()
                .zip(&self.cache.end)
                .map(|(a, b)| a + (b - a) * k)
                .collect(),
        )
    }
}

/// 엔티티의 트윈 트랙 목록. 트랙마다 따로 진행한다 (순서는 `delay`로).
#[derive(Component, Reflect, Debug, Clone, Default, PartialEq)]
pub struct Tween {
    /// 트랙들
    pub tracks: Vec<TweenTrack>,
    /// 모든 트랙이 끝나면 엔티티를 지운다
    pub despawn_when_done: bool,
}

impl Tween {
    /// 트랙 하나로 만든다.
    #[must_use]
    pub fn new(track: TweenTrack) -> Self {
        Self {
            tracks: vec![track],
            despawn_when_done: false,
        }
    }

    /// 트랙을 더한다.
    #[must_use]
    pub fn with(mut self, track: TweenTrack) -> Self {
        self.tracks.push(track);
        self
    }

    /// 트랙을 더한다 (실행 중에).
    pub fn add(&mut self, track: TweenTrack) {
        self.tracks.push(track);
    }

    /// 모든 트랙이 끝났는지.
    #[must_use]
    pub fn finished(&self) -> bool {
        self.tracks.iter().all(TweenTrack::finished)
    }
}

/// 이번 프레임에 끝난 트랙들 (엔티티, 트랙 이름). 다음 프레임 시작에 비운다.
#[derive(Debug, Clone, Default)]
pub struct TweenEvents {
    /// 끝난 트랙
    pub finished: Vec<(Entity, String)>,
}

/// 트윈 기능: `Tween` 등록, 진행, `tween.*` 명령.
#[derive(Debug, Clone, Copy, Default)]
pub struct TweenPlugin;

impl Plugin for TweenPlugin {
    fn build(&self, app: &mut App) {
        app.register_component::<Tween>()
            .insert_resource(TweenEvents::default())
            .add_systems(Stage::First, clear_events)
            .add_systems(Stage::Update, update_tweens)
            .register_command::<TweenPlay>()
            .register_command::<TweenStatus>()
            .register_command::<TweenStop>();
        #[cfg(feature = "script")]
        script::install(app);
    }
}

fn clear_events(mut events: ResMut<TweenEvents>) {
    events.finished.clear();
}

/// `Update`: 트랙을 진행하고 값을 쓴다.
pub fn update_tweens(world: &mut World) {
    let dt = world.resource::<Time>().map_or(0.0, Time::delta_secs);
    let entities: Vec<Entity> = world.query::<(Entity, &Tween)>().map(|(e, _)| e).collect();
    let mut finished = Vec::new();
    let mut despawn = Vec::new();
    for entity in entities {
        let Some((mut tracks, despawn_when_done)) = world
            .get_mut::<Tween>(entity)
            .map(|t| (std::mem::take(&mut t.tracks), t.despawn_when_done))
        else {
            continue;
        };
        for track in &mut tracks {
            if track.cache.done {
                continue;
            }
            track.cache.time += dt;
            if track.cache.time < track.delay {
                continue;
            }
            if track.cache.start.is_none() && !begin(world, entity, track) {
                track.cache.done = true;
                continue;
            }
            if let (Some(value), Some(target)) = (track.value(), track.cache.target.as_ref()) {
                target.write(world, entity, &value);
            }
            if track.phase().0 {
                track.cache.done = true;
                finished.push((entity, track.name.clone()));
            }
        }
        if despawn_when_done && tracks.iter().all(TweenTrack::finished) {
            despawn.push(entity);
        }
        if let Some(tween) = world.get_mut::<Tween>(entity) {
            tracks.append(&mut tween.tracks);
            tween.tracks = tracks;
        }
    }
    for entity in despawn {
        world.despawn_recursive(entity);
    }
    if let Some(events) = world.resource_mut::<TweenEvents>() {
        events.finished.extend(finished);
    }
}

/// 경로를 풀고 시작·끝 값을 정한다. 실패하면 `false` (오류는 트랙에).
fn begin(world: &mut World, entity: Entity, track: &mut TweenTrack) -> bool {
    let target = match Target::parse(world, &track.path) {
        Ok(target) => target,
        Err(error) => {
            tracing::warn!(%entity, path = %track.path, %error, "트윈 경로 오류");
            track.cache.error = Some(error.to_string());
            return false;
        }
    };
    let Some(current) = target.read(world, entity) else {
        track.cache.error = Some(format!("{}: 엔티티에 값이 없습니다", track.path));
        return false;
    };
    let start = track.from.clone().unwrap_or_else(|| current.clone());
    let fit = |v: &[f64]| -> Vec<f64> {
        (0..current.len())
            .map(|i| v.get(i).or(v.last()).copied().unwrap_or(0.0))
            .collect()
    };
    let start = fit(&start);
    let end = if track.relative {
        start
            .iter()
            .zip(fit(&track.to))
            .map(|(a, b)| a + b)
            .collect()
    } else {
        fit(&track.to)
    };
    track.cache.start = Some(start);
    track.cache.end = end;
    track.cache.target = Some(target);
    true
}

#[cfg(test)]
mod tests;
