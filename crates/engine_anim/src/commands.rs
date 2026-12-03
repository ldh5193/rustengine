//! `anim.*` 명령.

use engine_command::{Access, Command, CommandContext, CommandError, codes};
use engine_ecs::{Entity, Name, World};
use engine_reflect::Reflect;
use serde_json::{Value as Json, json};

use crate::{SpriteAnimator, SpriteSheets};

/// 클립을 재생한다. 같은 클립이면 이어서, `restart`면 처음부터.
#[derive(Reflect, Default)]
pub struct AnimPlay {
    /// 이름, 씬 키, 또는 ID
    pub entity: String,
    /// 클립 이름 (빼면 지금 클립)
    pub clip: Option<String>,
    /// 처음부터
    pub restart: Option<bool>,
    /// 재생 속도 배율
    pub speed: Option<f32>,
}

impl Command for AnimPlay {
    const NAME: &'static str = "anim.play";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let entity = ctx.resolve_entity(&self.entity)?;
        if let Some(clip) = &self.clip {
            let sheet = animator(ctx.world, entity, &self.entity)?.sheet.clone();
            let known = ctx
                .world
                .resource::<SpriteSheets>()
                .and_then(|s| s.get(&sheet))
                .and_then(|r| r.as_ref().ok())
                .map(|s| s.clips.iter().map(|c| c.name.clone()).collect::<Vec<_>>());
            if let Some(names) = known
                && !names.contains(clip)
            {
                return Err(CommandError::new(
                    codes::INVALID_VALUE,
                    format!("시트 {}에 클립 `{clip}`이 없습니다", sheet.path),
                )
                .hint(format!("있는 클립: {}", names.join(", "))));
            }
        }
        let a = ctx
            .world
            .get_mut::<SpriteAnimator>(entity)
            .ok_or_else(|| missing(&self.entity))?;
        if let Some(clip) = &self.clip {
            a.play(clip);
        }
        if self.restart == Some(true) {
            a.restart();
        }
        if let Some(speed) = self.speed {
            a.speed = speed;
        }
        a.playing = true;
        Ok(
            json!({ "entity": entity.to_string(), "clip": a.clip, "step": a.step, "speed": a.speed }),
        )
    }
}

/// 상태 머신 매개변수를 정하거나 트리거를 켠다.
#[derive(Reflect, Default)]
pub struct AnimSet {
    /// 이름, 씬 키, 또는 ID
    pub entity: String,
    /// 매개변수 또는 트리거 이름
    pub param: String,
    /// 값 (참·거짓은 1·0). 빼면 트리거로 켠다
    pub value: Option<f32>,
}

impl Command for AnimSet {
    const NAME: &'static str = "anim.set";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let entity = ctx.resolve_entity(&self.entity)?;
        let a = ctx
            .world
            .get_mut::<SpriteAnimator>(entity)
            .ok_or_else(|| missing(&self.entity))?;
        match self.value {
            Some(value) => a.set(&self.param, value),
            None => a.trigger(&self.param),
        }
        Ok(json!({ "entity": entity.to_string(), "state": a.state, "triggers": a.triggers() }))
    }
}

/// 스프라이트 애니메이션 상태: 클립, 프레임, 시간, 시트의 클립 목록, 상태 머신(상태·매개변수·트리거·마지막 전이). `entity`를 빼면 전체 목록.
#[derive(Reflect, Default)]
pub struct AnimStatus {
    /// 이름, 씬 키, 또는 ID
    pub entity: Option<String>,
}

impl Command for AnimStatus {
    const NAME: &'static str = "anim.status";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let Some(text) = self.entity else {
            let mut rows: Vec<(Entity, Json)> = ctx
                .world
                .query::<(Entity, &SpriteAnimator)>()
                .map(|(e, a)| {
                    (
                        e,
                        json!({ "entity": e.to_string(), "sheet": a.sheet.path, "clip": a.clip, "step": a.step }),
                    )
                })
                .collect();
            rows.sort_by_key(|(e, _)| e.to_bits());
            for (e, row) in &mut rows {
                row["name"] = json!(ctx.world.get::<Name>(*e).map(|n| n.0.clone()));
            }
            return Ok(
                json!({ "animators": rows.into_iter().map(|(_, r)| r).collect::<Vec<_>>() }),
            );
        };
        let entity = ctx.resolve_entity(&text)?;
        let a = animator(ctx.world, entity, &text)?.clone();
        let mut out = json!({
            "entity": entity.to_string(),
            "sheet": a.sheet.path,
            "clip": a.clip,
            "step": a.step,
            "time": a.time,
            "playing": a.playing,
            "speed": a.speed,
        });
        match ctx
            .world
            .resource::<SpriteSheets>()
            .and_then(|s| s.get(&a.sheet))
        {
            None => out["error"] = json!("시트를 아직 읽지 않았습니다 (다음 프레임에 읽음)"),
            Some(Err(error)) => out["error"] = json!(error),
            Some(Ok(sheet)) => {
                out["clips"] = sheet
                    .clips
                    .iter()
                    .map(|c| json!({ "name": c.name, "frames": c.frames, "fps": c.fps, "mode": format!("{:?}", c.mode) }))
                    .collect();
                if let Some(clip) = sheet.clip(&a.clip) {
                    let index = clip.frames[clip.frame_at((a.step as usize).min(clip.steps() - 1))];
                    let rect = sheet
                        .frames()
                        .get(index as usize)
                        .copied()
                        .unwrap_or_default();
                    out["frame"] = json!(index);
                    out["rect"] = json!([rect.x, rect.y, rect.w, rect.h]);
                    out["finished"] = json!(!a.playing && clip.mode == crate::PlayMode::Once);
                } else {
                    out["error"] = json!(format!("클립 `{}`이 시트에 없습니다", a.clip));
                }
                if sheet.machine.is_on() {
                    let params: serde_json::Map<String, Json> = sheet
                        .machine
                        .params
                        .iter()
                        .map(|p| (p.name.clone(), json!(a.param(&p.name).unwrap_or(p.value))))
                        .collect();
                    out["machine"] = json!({
                        "state": a.state,
                        "states": sheet.machine.states.iter().map(|s| &s.name).collect::<Vec<_>>(),
                        "params": params,
                        "triggers": a.triggers(),
                        "last_transition": a.last_transition(),
                    });
                }
            }
        }
        Ok(out)
    }
}

fn animator<'w>(
    world: &'w World,
    entity: Entity,
    text: &str,
) -> Result<&'w SpriteAnimator, CommandError> {
    world
        .get::<SpriteAnimator>(entity)
        .ok_or_else(|| missing(text))
}

fn missing(text: &str) -> CommandError {
    CommandError::new(
        codes::COMPONENT_MISSING,
        format!("{text}에 SpriteAnimator가 없습니다"),
    )
}
