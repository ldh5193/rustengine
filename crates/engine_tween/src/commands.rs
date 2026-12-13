//! `tween.*` 명령.

use engine_command::{Access, Command, CommandContext, CommandError, Json, codes, json};
use engine_reflect::Reflect;

use crate::{Ease, Tween, TweenTrack};

/// 엔티티에 트윈 트랙을 더한다 (없으면 `Tween`을 붙인다).
#[derive(Reflect, Default)]
pub struct TweenPlay {
    /// 이름, 씬 키, 또는 ID
    entity: String,
    /// 대상 경로 (`Transform.translation.y`, `Sprite.color.a`, `Player.speed` ..)
    path: String,
    /// 끝 값 (성분 수만큼, 하나면 모든 성분에)
    to: Vec<f64>,
    /// 시작 값 (없으면 지금 값)
    from: Option<Vec<f64>>,
    /// 시간 (초, 기본 0.3)
    duration: Option<f32>,
    /// 곡선 (기본 `OutQuad`)
    ease: Option<Ease>,
    /// 지연 (초)
    delay: Option<f32>,
    /// 추가 반복 (-1 = 무한)
    repeat: Option<i32>,
    /// 왕복
    yoyo: Option<bool>,
    /// `to`를 지금 값에 더할 양으로
    relative: Option<bool>,
    /// 트랙 이름
    name: Option<String>,
}

impl Command for TweenPlay {
    const NAME: &'static str = "tween.play";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let entity = ctx.resolve_entity(&self.entity)?;
        crate::Target::parse(ctx.world, &self.path)
            .map_err(|e| CommandError::new(codes::INVALID_ARGS, e.to_string()))?;
        let defaults = TweenTrack::default();
        let track = TweenTrack {
            name: self.name.unwrap_or_default(),
            path: self.path,
            from: self.from,
            to: self.to,
            relative: self.relative.unwrap_or(false),
            duration: self.duration.unwrap_or(defaults.duration),
            delay: self.delay.unwrap_or(0.0),
            ease: self.ease.unwrap_or(defaults.ease),
            repeat: self.repeat.unwrap_or(0),
            yoyo: self.yoyo.unwrap_or(false),
            cache: defaults.cache,
        };
        let world = &mut *ctx.world;
        if let Some(tween) = world.get_mut::<Tween>(entity) {
            tween.add(track);
        } else {
            world.insert(entity, Tween::new(track));
        }
        let tracks = world.get::<Tween>(entity).map_or(0, |t| t.tracks.len());
        Ok(json!({ "entity": entity.to_string(), "tracks": tracks }))
    }
}

/// 엔티티의 트윈 트랙: 경로·진행·끝남·오류·지금 값.
#[derive(Reflect, Default)]
pub struct TweenStatus {
    /// 이름, 씬 키, 또는 ID
    entity: String,
}

impl Command for TweenStatus {
    const NAME: &'static str = "tween.status";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let entity = ctx.resolve_entity(&self.entity)?;
        let world = &*ctx.world;
        let Some(tween) = world.get::<Tween>(entity) else {
            return Ok(json!({ "entity": entity.to_string(), "tracks": [] }));
        };
        let tracks: Vec<Json> = tween
            .tracks
            .iter()
            .map(|t| {
                let now = crate::Target::parse(world, &t.path)
                    .ok()
                    .and_then(|target| target.read(world, entity));
                json!({
                    "name": t.name,
                    "path": t.path,
                    "ease": format!("{:?}", t.ease),
                    "progress": t.progress(),
                    "finished": t.finished(),
                    "error": t.error(),
                    "value": now,
                })
            })
            .collect();
        Ok(json!({ "entity": entity.to_string(), "tracks": tracks }))
    }
}

/// 트윈을 멈춘다: `name`이 있으면 그 트랙만, 없으면 전부 (값은 지금 그대로 둔다).
#[derive(Reflect, Default)]
pub struct TweenStop {
    /// 이름, 씬 키, 또는 ID
    entity: String,
    /// 트랙 이름
    name: Option<String>,
}

impl Command for TweenStop {
    const NAME: &'static str = "tween.stop";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let entity = ctx.resolve_entity(&self.entity)?;
        let removed = match (&self.name, ctx.world.get_mut::<Tween>(entity)) {
            (Some(name), Some(tween)) => {
                let before = tween.tracks.len();
                tween.tracks.retain(|t| &t.name != name);
                before - tween.tracks.len()
            }
            (None, Some(_)) => ctx
                .world
                .remove::<Tween>(entity)
                .map_or(0, |t| t.tracks.len()),
            (_, None) => 0,
        };
        Ok(json!({ "entity": entity.to_string(), "stopped": removed }))
    }
}
