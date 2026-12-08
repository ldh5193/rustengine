//! `particle.*` 명령.

use engine_asset::AssetRef;
use engine_command::{Access, Command, CommandContext, CommandError};
use engine_ecs::{Entity, Name};
use engine_reflect::Reflect;
use engine_transform::Transform;
use serde_json::{Value as Json, json};

use crate::{ParticleEmitter, ParticleStats};

/// 한 번 뿜고 사라지는 효과를 월드 위치에 놓는다. 돌려준 `entity`로 `particle.stats`에서 찾는다.
#[derive(Reflect, Default)]
pub struct ParticleSpawn {
    /// 효과 경로 (예: `effects/spark.particle.ron`)
    pub effect: String,
    /// 월드 x
    pub x: f64,
    /// 월드 y
    pub y: f64,
    /// 그리기 순서 z (기본 10)
    pub z: Option<f64>,
}

impl Command for ParticleSpawn {
    const NAME: &'static str = "particle.spawn";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let entity = ctx.world.spawn((
            Name::new("particles"),
            Transform::from_xyz(self.x, self.y, self.z.unwrap_or(10.0)),
            ParticleEmitter {
                effect: AssetRef::path(self.effect),
                despawn_when_done: true,
                ..ParticleEmitter::default()
            },
        ));
        Ok(json!({ "entity": entity.to_string() }))
    }
}

/// 파티클 집계: 이미터별 효과·살아 있는 입자 수·흐른 시간 (3D는 `emitters3d`: 메시 입자 여부·가장 낮은 입자 높이), 전체 입자 수, 시뮬레이션 시간 (µs).
#[derive(Reflect, Default)]
pub struct ParticleStatsCommand {}

impl Command for ParticleStatsCommand {
    const NAME: &'static str = "particle.stats";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let mut rows: Vec<(Entity, Json)> = ctx
            .world
            .query::<(Entity, &ParticleEmitter)>()
            .map(|(e, p)| {
                (
                    e,
                    json!({
                        "entity": e.to_string(),
                        "effect": p.effect.path,
                        "alive": p.alive(),
                        "time": p.time,
                        "playing": p.playing,
                    }),
                )
            })
            .collect();
        rows.sort_by_key(|(e, _)| e.to_bits());
        let mut rows3d: Vec<(Entity, Json)> = ctx
            .world
            .query::<(Entity, &crate::ParticleEmitter3d)>()
            .map(|(e, p)| {
                (
                    e,
                    json!({
                        "entity": e.to_string(),
                        "effect": p.effect.path,
                        "alive": p.alive(),
                        "mesh": p.mesh.is_some(),
                        "lowest": p.lowest(),
                    }),
                )
            })
            .collect();
        rows3d.sort_by_key(|(e, _)| e.to_bits());
        let stats = ctx
            .world
            .resource::<ParticleStats>()
            .copied()
            .unwrap_or_default();
        Ok(json!({
            "emitters": rows.into_iter().map(|(_, r)| r).collect::<Vec<_>>(),
            "emitters3d": rows3d.into_iter().map(|(_, r)| r).collect::<Vec<_>>(),
            "alive": stats.alive,
            "micros": stats.micros,
        }))
    }
}
