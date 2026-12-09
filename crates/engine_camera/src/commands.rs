//! `camera3d.*` 명령: 3인칭 카메라 조사.

use engine_command::{Access, Command, CommandContext, CommandError, Json, codes, json};
use engine_ecs::Entity;
use engine_reflect::Reflect;
use engine_transform::Transform;
use glam::DVec3;

use crate::CameraFollow3d;

fn d3(v: DVec3) -> Json {
    json!([v.x, v.y, v.z])
}

/// 3인칭 카메라 상태: 대상·각도·원하는 거리·실제 거리(벽에 막힘).
#[derive(Reflect, Default)]
pub struct Camera3dStatus {
    /// 카메라 엔티티 (빼면 첫 `CameraFollow3d`)
    entity: Option<String>,
}

impl Command for Camera3dStatus {
    const NAME: &'static str = "camera3d.status";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let entity = match &self.entity {
            Some(e) => ctx.resolve_entity(e)?,
            None => ctx
                .world
                .query::<(Entity, &CameraFollow3d)>()
                .map(|(e, _)| e)
                .next()
                .ok_or_else(|| {
                    CommandError::new(codes::INVALID_VALUE, "CameraFollow3d가 없습니다")
                })?,
        };
        let c = ctx
            .world
            .get::<CameraFollow3d>(entity)
            .cloned()
            .ok_or_else(|| CommandError::new(codes::INVALID_VALUE, "CameraFollow3d가 없습니다"))?;
        let position = ctx
            .world
            .get::<Transform>(entity)
            .map_or(DVec3::ZERO, |t| t.translation);
        Ok(json!({
            "entity": entity.to_string(), "target": c.target,
            "yaw": c.yaw, "pitch": c.pitch, "distance": c.distance,
            "actual_distance": c.cache.actual, "blocked": c.cache.blocked,
            "position": d3(position), "pivot": c.cache.pivot.map(d3),
        }))
    }
}
