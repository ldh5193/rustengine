//! `anim3d.*` 명령: 재생 상태 조사, 매개변수 설정, 클립 재생.

use engine_asset::Assets;
use engine_command::{Access, Command, CommandContext, CommandError};
use engine_graphics::{GltfModel, GltfNodes};
use engine_reflect::Reflect;
use serde_json::{Value as Json, json};

use super::Animator3d;
use crate::three::sample::blend_weights;

/// 3D 애니메이터 상태: 상태·클립·시간·섞기 가중치·매개변수, `bone`을 주면 그 뼈의 월드 위치.
#[derive(Reflect, Default)]
pub struct Anim3dStatus {
    /// 이름, 씬 키, 또는 ID (`Animator3d`가 붙은 엔티티)
    pub entity: String,
    /// 위치를 볼 뼈 이름
    pub bone: Option<String>,
}

impl Command for Anim3dStatus {
    const NAME: &'static str = "anim3d.status";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let entity = ctx.resolve_entity(&self.entity)?;
        let world = &*ctx.world;
        let a = world
            .get::<Animator3d>(entity)
            .ok_or_else(|| missing(&self.entity))?;
        let nodes = world.get::<GltfNodes>(entity);
        let clips: Vec<Json> = nodes
            .and_then(|n| {
                world
                    .resource::<Assets<GltfModel>>()
                    .and_then(|m| m.get(n.asset))
            })
            .map_or_else(Vec::new, |m| {
                m.animations
                    .iter()
                    .map(|c| json!({ "name": c.name, "duration": c.duration }))
                    .collect()
            });
        let bone = self.bone.as_deref().and_then(|name| {
            let e = nodes?.find(world, name)?;
            let g = world.get::<engine_transform::GlobalTransform>(e)?;
            Some(json!([g.translation.x, g.translation.y, g.translation.z]))
        });
        Ok(json!({
            "entity": entity.to_string(),
            "clip": a.cache.playing,
            "time": a.cache.time,
            "weight": a.weight(),
            "fading_from": a.cache.previous.as_ref().map(|(c, _)| c.clone()),
            "root_delta": a.root_motion.then_some([a.cache.root_delta.x, a.cache.root_delta.y, a.cache.root_delta.z]),
            "blend": blend_weights(a, &a.cache.playing).map(|w| {
                w.into_iter()
                    .map(|(clip, weight)| json!({ "clip": clip, "weight": weight }))
                    .collect::<Vec<_>>()
            }),
            "state": a.state,
            "params": a.params.iter().map(|p| json!({ "name": p.name, "value": p.value })).collect::<Vec<_>>(),
            "triggers": a.cache.triggers,
            "last_transition": a.cache.last_transition,
            "clips": clips,
            "loaded": nodes.is_some(),
            "bone": bone,
        }))
    }
}

/// 3D 애니메이터 매개변수를 정한다 (`value`를 빼면 트리거).
#[derive(Reflect, Default)]
pub struct Anim3dSet {
    /// 이름, 씬 키, 또는 ID
    pub entity: String,
    /// 매개변수·트리거 이름
    pub param: String,
    /// 값 (빼면 트리거)
    pub value: Option<f32>,
}

impl Command for Anim3dSet {
    const NAME: &'static str = "anim3d.set";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let entity = ctx.resolve_entity(&self.entity)?;
        let a = ctx
            .world
            .get_mut::<Animator3d>(entity)
            .ok_or_else(|| missing(&self.entity))?;
        match self.value {
            Some(v) => a.set(&self.param, v),
            None => a.trigger(&self.param),
        }
        Ok(json!({ "entity": entity.to_string(), "param": self.param, "value": self.value }))
    }
}

/// 3D 클립을 재생한다 (상태 머신이 있으면 다음 프레임에 상태가 이긴다).
#[derive(Reflect, Default)]
pub struct Anim3dPlay {
    /// 이름, 씬 키, 또는 ID
    pub entity: String,
    /// glTF 애니메이션 이름
    pub clip: String,
    /// 섞는 시간 (초)
    pub fade: Option<f32>,
    /// 재생 속도 배율
    pub speed: Option<f32>,
}

impl Command for Anim3dPlay {
    const NAME: &'static str = "anim3d.play";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let entity = ctx.resolve_entity(&self.entity)?;
        let a = ctx
            .world
            .get_mut::<Animator3d>(entity)
            .ok_or_else(|| missing(&self.entity))?;
        if let Some(fade) = self.fade {
            a.fade = fade;
        }
        if let Some(speed) = self.speed {
            a.speed = speed;
        }
        a.play(&self.clip);
        a.playing = true;
        Ok(json!({ "entity": entity.to_string(), "clip": self.clip }))
    }
}

fn missing(entity: &str) -> CommandError {
    CommandError::component_missing(entity, "Animator3d")
        .hint("glTF 모델(`GltfScene`)이 붙은 엔티티에 `Animator3d`를 붙이세요")
}
