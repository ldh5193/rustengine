//! 애니메이션: 스프라이트 시트 플립북 (`SpriteAnimator` + `*.sheet.ron`).

mod commands;
#[cfg(feature = "script")]
mod script;
mod sheet;

use std::collections::HashMap;
use std::sync::Arc;

use engine_app::{App, Plugin, Stage};
use engine_asset::{AssetId, AssetRef, AssetServer};
use engine_command::CommandAppExt;
use engine_ecs::{Commands, Component, Entity, Query, Res, ResMut, With, Without};
use engine_graphics::{ImageRect, Sprite};
use engine_reflect::Reflect;
use engine_scene::SceneAppExt;
use engine_time::Time;

pub use commands::{AnimPlay, AnimStatus};
pub use sheet::{ClipEvent, PlayMode, SheetCache, SheetClip, SheetGrid, SpriteSheet};

/// 스프라이트 시트의 클립을 재생해 같은 엔티티의 `Sprite` 이미지·영역을 바꾼다.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct SpriteAnimator {
    /// 스프라이트 시트 (`*.sheet.ron`)
    pub sheet: AssetRef,
    /// 재생할 클립. 바꾸면 처음부터 재생
    pub clip: String,
    /// 재생 속도 배율
    pub speed: f32,
    /// 재생 중
    pub playing: bool,
    /// 재생 순서 위치 (핑퐁은 되돌아오는 프레임 포함)
    pub step: u32,
    /// 지금 프레임에서 흐른 시간 (초)
    pub time: f32,
    /// 실행 중 캐시 (저장하지 않음, `..Default::default()`로 채운다)
    #[reflect(skip)]
    pub cache: AnimatorCache,
}

/// `SpriteAnimator`의 실행 중 캐시. 내용은 엔진만 쓴다.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AnimatorCache(Option<Bound>);

/// 마지막으로 맞춘 시트·클립. 매 프레임 해시 찾기 없이 재생하려고 둔다.
#[derive(Debug, Clone)]
struct Bound {
    sheet: AssetRef,
    clip: String,
    generation: u64,
    data: Arc<SpriteSheet>,
    index: usize,
}

impl PartialEq for Bound {
    fn eq(&self, other: &Self) -> bool {
        self.sheet == other.sheet && self.clip == other.clip
    }
}

impl Default for SpriteAnimator {
    fn default() -> Self {
        Self {
            sheet: AssetRef::default(),
            clip: String::new(),
            speed: 1.0,
            playing: true,
            step: 0,
            time: 0.0,
            cache: AnimatorCache::default(),
        }
    }
}

impl SpriteAnimator {
    /// 시트와 클립으로 만든다.
    #[must_use]
    pub fn new(sheet: impl Into<String>, clip: impl Into<String>) -> Self {
        Self {
            sheet: AssetRef::path(sheet),
            clip: clip.into(),
            ..Self::default()
        }
    }

    /// 클립을 바꾼다 (같은 클립이면 그대로 이어서).
    pub fn play(&mut self, clip: &str) {
        if self.clip != clip {
            clip.clone_into(&mut self.clip);
        }
        self.playing = true;
    }

    /// 지금 클립을 처음부터 다시.
    pub fn restart(&mut self) {
        self.step = 0;
        self.time = 0.0;
        self.playing = true;
    }
}

/// 이번 프레임에 나간 애니메이션 이벤트 (매 프레임 비움).
#[derive(Debug, Default)]
pub struct AnimationEvents {
    /// (엔티티, 클립, 이벤트 이름). 한 번 재생 클립이 끝나면 이름 `end`.
    pub events: Vec<(Entity, String, String)>,
}

/// 읽은 시트 (에셋 ID별). 오류도 남겨 `anim.status`가 보여 준다.
#[derive(Debug, Default)]
pub struct SpriteSheets {
    sheets: HashMap<AssetId, Result<Arc<SpriteSheet>, String>>,
    ids: HashMap<AssetRef, AssetId>,
    generation: u64,
}

impl SpriteSheets {
    /// 참조로 시트를 찾는다 (아직 안 읽었으면 `None`).
    #[must_use]
    pub fn get(&self, reference: &AssetRef) -> Option<&Result<Arc<SpriteSheet>, String>> {
        self.sheets.get(self.ids.get(reference)?)
    }

    /// 다시 읽을 때마다 바뀌는 번호.
    #[must_use]
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// 시트를 찾고, 처음이면 읽는다 (실패하면 `None`, 오류는 [`SpriteSheets::get`]에 남음).
    pub fn load(
        &mut self,
        server: &mut AssetServer,
        reference: &AssetRef,
    ) -> Option<Arc<SpriteSheet>> {
        let id = if let Some(id) = self.ids.get(reference) {
            *id
        } else {
            let id = server.resolve(reference)?;
            self.ids.insert(reference.clone(), id);
            id
        };
        let slot = self.sheets.entry(id).or_insert_with(|| {
            let loaded = read_sheet(server, id);
            if let Err(error) = &loaded {
                tracing::error!(path = %reference.path, %error, "스프라이트 시트 읽기 실패");
            }
            loaded
        });
        slot.as_ref().ok().cloned()
    }

    fn reload(&mut self, server: &mut AssetServer) {
        for id in server.take_changed("sheet") {
            let Some(slot) = self.sheets.get_mut(&id) else {
                continue;
            };
            match read_sheet(server, id) {
                Ok(sheet) => *slot = Ok(sheet),
                Err(error) => {
                    tracing::error!(%error, "스프라이트 시트 다시 읽기 실패 (이전 시트를 계속 씀)");
                    if slot.is_err() {
                        *slot = Err(error);
                    }
                }
            }
            self.generation += 1;
        }
    }
}

/// 애니메이션 기능: `SpriteAnimator` 등록, 시트 읽기·핫 리로드, `anim.*` 명령.
#[derive(Debug, Clone, Copy, Default)]
pub struct AnimPlugin;

impl Plugin for AnimPlugin {
    fn build(&self, app: &mut App) {
        app.register_component::<SpriteAnimator>()
            .insert_resource(SpriteSheets::default())
            .insert_resource(AnimationEvents::default())
            .register_command::<AnimPlay>()
            .register_command::<AnimStatus>()
            .add_systems(Stage::PostUpdate, add_missing_sprites)
            .add_systems(Stage::PostUpdate, animate);
        #[cfg(feature = "script")]
        script::install(app);
    }
}

fn add_missing_sprites(
    commands: &mut Commands,
    q: Query<Entity, (With<SpriteAnimator>, Without<Sprite>)>,
) {
    for entity in &q {
        commands.insert(
            entity,
            Sprite {
                size: glam::Vec2::ZERO,
                ..Sprite::default()
            },
        );
    }
}

fn read_sheet(server: &mut AssetServer, id: AssetId) -> Result<Arc<SpriteSheet>, String> {
    let text = server.read_text(id)?;
    SpriteSheet::parse(&text).map(Arc::new)
}

fn animate(
    time: Res<Time>,
    mut server: ResMut<AssetServer>,
    mut sheets: ResMut<SpriteSheets>,
    mut events: ResMut<AnimationEvents>,
    mut q: Query<(Entity, &mut SpriteAnimator, &mut Sprite)>,
) {
    engine_diag::profile_scope!("animate_sprites");
    events.events.clear();
    sheets.reload(&mut server);
    let dt = time.delta_secs();
    for (entity, animator, sprite) in &mut q {
        if !bind(animator, &mut sheets, &mut server) {
            continue;
        }
        let SpriteAnimator {
            cache: AnimatorCache(Some(bound)),
            step,
            time,
            playing,
            speed,
            ..
        } = &mut *animator
        else {
            continue;
        };
        let clip = &bound.data.clips[bound.index];
        if *step as usize >= clip.steps() {
            *step = 0;
        }
        let mut head = Playhead {
            step: *step,
            time: *time,
            playing: *playing,
        };
        head.advance(entity, clip, dt * speed.max(0.0), &mut events.events);
        (*step, *time, *playing) = (head.step, head.time, head.playing);
        let frame = clip.frames[clip.frame_at(*step as usize)] as usize;
        let rect = bound.data.frames().get(frame).copied().unwrap_or_default();
        apply(sprite, &bound.data.image, rect);
    }
}

/// 시트·클립을 맞춘다. 클립이나 시트가 바뀌었으면 처음부터 (복원 직후 첫 맞춤은 위치 유지).
fn bind(
    animator: &mut SpriteAnimator,
    sheets: &mut SpriteSheets,
    server: &mut AssetServer,
) -> bool {
    if let Some(b) = &animator.cache.0
        && b.generation == sheets.generation
        && b.sheet == animator.sheet
        && b.clip == animator.clip
    {
        return true;
    }
    let Some(data) = sheets.load(server, &animator.sheet) else {
        return false;
    };
    let Some(index) = data.clips.iter().position(|c| c.name == animator.clip) else {
        return false;
    };
    let changed = animator
        .cache
        .0
        .as_ref()
        .is_some_and(|b| b.sheet != animator.sheet || b.clip != animator.clip);
    if changed {
        animator.step = 0;
        animator.time = 0.0;
        animator.playing = true;
    }
    animator.cache.0 = Some(Bound {
        sheet: animator.sheet.clone(),
        clip: animator.clip.clone(),
        generation: sheets.generation,
        data,
        index,
    });
    true
}

struct Playhead {
    step: u32,
    time: f32,
    playing: bool,
}

impl Playhead {
    fn advance(
        &mut self,
        entity: Entity,
        clip: &SheetClip,
        dt: f32,
        events: &mut Vec<(Entity, String, String)>,
    ) {
        if !self.playing {
            return;
        }
        let steps = clip.steps();
        self.time += dt;
        for _ in 0..1024 {
            let step = self.step as usize;
            let length = clip.duration(clip.frame_at(step));
            if self.time < length {
                return;
            }
            if clip.mode == PlayMode::Once && step + 1 >= steps {
                self.time = length;
                self.playing = false;
                events.push((entity, clip.name.clone(), "end".to_owned()));
                return;
            }
            self.time -= length;
            let next = (step + 1) % steps;
            self.step = u32::try_from(next).unwrap_or(0);
            let frame = clip.frame_at(next);
            for event in clip.events.iter().filter(|e| e.frame as usize == frame) {
                events.push((entity, clip.name.clone(), event.name.clone()));
            }
        }
        self.time = 0.0;
    }
}

fn apply(sprite: &mut Sprite, image: &AssetRef, rect: ImageRect) {
    if sprite.image.as_ref() != Some(image) {
        sprite.image = Some(image.clone());
    }
    sprite.rect = rect;
}

#[cfg(test)]
mod tests;
