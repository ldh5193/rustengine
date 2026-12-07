//! `terrain.*` 명령: 붓(높이기·평평하게·칠하기), 높이 조회, 파일로 저장. 좌표는 월드 x·z.

use engine_asset::AssetServer;
use engine_command::{Access, Command, CommandContext, CommandError, Json, codes, json};
use engine_ecs::Entity;
use engine_reflect::Reflect;
use engine_transform::GlobalTransform;

use crate::{Terrain, encode_heights, encode_splat};

fn terrain_at(
    ctx: &mut CommandContext<'_>,
    name: &str,
) -> Result<(Entity, f32, f32), CommandError> {
    let entity = ctx.resolve_entity(name)?;
    if ctx
        .world
        .get::<Terrain>(entity)
        .is_none_or(|t| t.data.side == 0)
    {
        return Err(CommandError::new(
            codes::INVALID_VALUE,
            format!("`{name}`에 읽힌 Terrain이 없습니다"),
        )
        .hint("지형이 처음 프레임에 읽힌 뒤 (time_step 1) 다시 하세요"));
    }
    let origin = ctx
        .world
        .get::<GlobalTransform>(entity)
        .map_or(glam::DVec3::ZERO, |g| g.translation);
    #[expect(clippy::cast_possible_truncation, reason = "지형 로컬 좌표")]
    Ok((entity, origin.x as f32, origin.z as f32))
}

fn report(ctx: &CommandContext<'_>, entity: Entity, touched: usize, (x, z): (f32, f32)) -> Json {
    let t = ctx.world.get::<Terrain>(entity);
    json!({
        "entity": entity.to_string(),
        "vertices": touched,
        "height": t.and_then(|t| t.height_at(x, z)),
        "edits": t.map(|t| t.data.edits),
    })
}

/// 붓으로 땅을 높인다 (가운데가 가장 많이, 가장자리로 부드럽게). `amount`가 음수면 낮춘다.
#[derive(Reflect, Default)]
pub struct TerrainRaise {
    /// 지형 엔티티 (이름·씬 키·ID)
    entity: String,
    /// 월드 x
    x: f32,
    /// 월드 z
    z: f32,
    /// 붓 반지름 (m)
    radius: f32,
    /// 가운데에서 바꿀 높이 (m)
    amount: f32,
}

impl Command for TerrainRaise {
    const NAME: &'static str = "terrain.raise";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let (entity, ox, oz) = terrain_at(ctx, &self.entity)?;
        let at = (self.x - ox, self.z - oz);
        let t = ctx
            .world
            .get_mut::<Terrain>(entity)
            .ok_or_else(|| CommandError::new(codes::INTERNAL, "지형 없음"))?;
        let delta = self.amount / t.height.max(1e-4);
        let touched = t.brush(at, self.radius, |h, w| h + delta * w);
        Ok(report(ctx, entity, touched, at))
    }
}

/// 붓 안을 한 높이로 평평하게 (`height`를 빼면 붓 가운데 높이).
#[derive(Reflect, Default)]
pub struct TerrainFlatten {
    /// 지형 엔티티
    entity: String,
    /// 월드 x
    x: f32,
    /// 월드 z
    z: f32,
    /// 붓 반지름 (m)
    radius: f32,
    /// 맞출 높이 (m)
    height: Option<f32>,
}

impl Command for TerrainFlatten {
    const NAME: &'static str = "terrain.flatten";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let (entity, ox, oz) = terrain_at(ctx, &self.entity)?;
        let at = (self.x - ox, self.z - oz);
        let t = ctx
            .world
            .get_mut::<Terrain>(entity)
            .ok_or_else(|| CommandError::new(codes::INTERNAL, "지형 없음"))?;
        let target = self
            .height
            .or_else(|| t.height_at(at.0, at.1))
            .unwrap_or(0.0)
            / t.height.max(1e-4);
        let touched = t.brush(at, self.radius, |h, w| h + (target - h) * w);
        Ok(report(ctx, entity, touched, at))
    }
}

/// 붓으로 레이어를 칠한다 (스플랫 비율).
#[derive(Reflect, Default)]
pub struct TerrainPaint {
    /// 지형 엔티티
    entity: String,
    /// 월드 x
    x: f32,
    /// 월드 z
    z: f32,
    /// 붓 반지름 (m)
    radius: f32,
    /// 레이어 번호 (0..3)
    layer: u32,
    /// 세기 (0..1, 기본 1)
    strength: Option<f32>,
}

impl Command for TerrainPaint {
    const NAME: &'static str = "terrain.paint";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let (entity, ox, oz) = terrain_at(ctx, &self.entity)?;
        let at = (self.x - ox, self.z - oz);
        let t = ctx
            .world
            .get_mut::<Terrain>(entity)
            .ok_or_else(|| CommandError::new(codes::INTERNAL, "지형 없음"))?;
        let touched = t.paint(
            at,
            self.radius,
            self.layer as usize,
            self.strength.unwrap_or(1.0),
        );
        Ok(report(ctx, entity, touched, at))
    }
}

/// 월드 (x, z)의 지형 높이 (월드 y).
#[derive(Reflect, Default)]
pub struct TerrainHeight {
    /// 지형 엔티티
    entity: String,
    /// 월드 x
    x: f32,
    /// 월드 z
    z: f32,
}

impl Command for TerrainHeight {
    const NAME: &'static str = "terrain.height";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let (entity, ox, oz) = terrain_at(ctx, &self.entity)?;
        let y = ctx
            .world
            .get::<GlobalTransform>(entity)
            .map_or(0.0, |g| g.translation.y);
        let t = ctx.world.get::<Terrain>(entity);
        let h = t.and_then(|t| t.height_at(self.x - ox, self.z - oz));
        Ok(json!({
            "entity": entity.to_string(),
            "height": h.map(|h| y + f64::from(h)),
            "inside": h.is_some(),
            "side": t.map(|t| t.data.side),
        }))
    }
}

/// 편집한 높이·스플랫을 지형의 `heightmap`·`splatmap` 파일로 저장한다 (높이는 16비트 회색 PNG).
#[derive(Reflect, Default)]
pub struct TerrainSave {
    /// 지형 엔티티
    entity: String,
}

impl Command for TerrainSave {
    const NAME: &'static str = "terrain.save";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let (entity, ..) = terrain_at(ctx, &self.entity)?;
        let t = ctx
            .world
            .get::<Terrain>(entity)
            .cloned()
            .ok_or_else(|| CommandError::new(codes::INTERNAL, "지형 없음"))?;
        let server = ctx
            .world
            .resource::<AssetServer>()
            .ok_or_else(|| CommandError::new(codes::INTERNAL, "AssetServer 없음"))?;
        let mut written = Vec::new();
        let fail = |e: String| CommandError::new(codes::INTERNAL, e);
        if let Some(reference) = &t.heightmap {
            let bytes = encode_heights(t.data.side, &t.data.heights).map_err(fail)?;
            let path = server.path(&reference.path);
            engine_platform::fs::write_output_file(&path, &bytes)
                .map_err(|e| fail(e.to_string()))?;
            written.push(reference.path.clone());
        }
        if let Some(reference) = &t.splatmap {
            let bytes = encode_splat(t.data.side, &t.data.splat).map_err(fail)?;
            let path = server.path(&reference.path);
            engine_platform::fs::write_output_file(&path, &bytes)
                .map_err(|e| fail(e.to_string()))?;
            written.push(reference.path.clone());
        }
        if written.is_empty() {
            return Err(CommandError::new(
                codes::INVALID_VALUE,
                "heightmap·splatmap 경로가 없습니다",
            )
            .hint("Terrain.heightmap에 저장할 PNG 경로를 넣으세요"));
        }
        Ok(json!({ "entity": entity.to_string(), "written": written }))
    }
}
