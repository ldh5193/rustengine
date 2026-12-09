//! 지형 명령: 붓 한 번 쓰기.

use engine_command::{Access, Command, CommandContext, CommandError, Json, codes, json};
use engine_reflect::Reflect;
use glam::DVec3;

use crate::EditorState;

/// 선택한(또는 `key`) 지형에 붓을 한 번 쓴다: `mode` raise·lower·flatten·paint, 월드 `x`·`z`. 저장(`editor.save`)하면 PNG도 쓴다.
#[derive(Reflect, Default)]
pub struct EditorTerrain {
    /// 지형 엔티티 키 (빼면 선택)
    key: Option<String>,
    /// raise·lower·flatten·paint
    mode: String,
    /// 월드 x
    x: f64,
    /// 월드 z
    z: f64,
    /// 반지름 (m, 기본 5)
    radius: Option<f32>,
    /// 높이(m)·칠하기 세기 (기본 0.2)
    amount: Option<f32>,
    /// 칠할 레이어
    layer: Option<u32>,
}

impl Command for EditorTerrain {
    const NAME: &'static str = "editor.terrain";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let mode = crate::terrain_tool::TerrainMode::parse(&self.mode).ok_or_else(|| {
            CommandError::new(
                codes::INVALID_ARGS,
                format!("mode는 raise·lower·flatten·paint: {}", self.mode),
            )
        })?;
        let key = self
            .key
            .or_else(|| {
                ctx.world
                    .resource::<EditorState>()
                    .and_then(|s| s.selected.clone())
            })
            .ok_or_else(|| CommandError::new(codes::INVALID_ARGS, "지형 키나 선택이 필요합니다"))?;
        let entity = ctx
            .world
            .resource::<crate::preview::Preview>()
            .and_then(|p| p.entity(&key))
            .ok_or_else(|| {
                CommandError::new(
                    codes::INVALID_ARGS,
                    format!("`{key}` 엔티티가 미리 보기에 없습니다"),
                )
            })?;
        let mut brush = crate::terrain_tool::TerrainBrush {
            radius: self.radius.unwrap_or(5.0),
            amount: self.amount.unwrap_or(0.2),
            layer: self.layer.unwrap_or(0) as usize,
            flatten_to: None,
        };
        let point = DVec3::new(self.x, 0.0, self.z);
        let touched = crate::terrain_tool::apply(ctx.world, entity, mode, point, &mut brush);
        if touched == 0 {
            return Err(CommandError::new(
                codes::INVALID_VALUE,
                format!("`{key}`는 읽힌 지형이 아니거나 붓이 지형 밖입니다"),
            ));
        }
        if let Some(s) = ctx.world.resource_mut::<EditorState>()
            && !s.terrain_edited.contains(&key)
        {
            s.terrain_edited.push(key.clone());
        }
        #[expect(clippy::cast_possible_truncation, reason = "지형 로컬 좌표")]
        let height = ctx
            .world
            .get::<engine_terrain::Terrain>(entity)
            .and_then(|t| {
                let origin = ctx
                    .world
                    .get::<engine_transform::GlobalTransform>(entity)
                    .map_or(DVec3::ZERO, |g| g.translation);
                t.height_at((self.x - origin.x) as f32, (self.z - origin.z) as f32)
            });
        Ok(json!({ "key": key, "vertices": touched, "height": height }))
    }
}
