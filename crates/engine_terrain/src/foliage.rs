//! 지형 초목: 스플랫 레이어 비율·경사로 자리를 골라 메시 인스턴스(나무·풀·바위)를 흩뿌린다. 같은 시드면 같은 자리.

use engine_command::{Access, Command, CommandContext, CommandError, Json, codes, json};
use engine_ecs::{Component, Entity, World};
use engine_graphics::{Lod3d, Material3d, Mesh3d, MeshSource};
use engine_reflect::Reflect;
use engine_scene::Transient;
use engine_transform::{Quat, Transform, Vec3};
use glam::Vec2;

use crate::Terrain;

/// 초목 한 종류.
#[derive(Reflect, Debug, Clone, PartialEq)]
#[reflect(default)]
pub struct FoliageLayer {
    /// 메시
    pub mesh: MeshSource,
    /// 머티리얼
    pub material: Material3d,
    /// 1 m²당 개수 (레이어 비율이 1인 곳)
    pub density: f32,
    /// 이 스플랫 레이어 위에만 (0..3)
    pub splat_layer: u32,
    /// 레이어 비율이 이보다 작으면 두지 않음
    pub min_weight: f32,
    /// 이보다 가파르면 두지 않음 (도)
    pub max_slope: f32,
    /// 크기 무작위 범위 (최소, 최대)
    pub scale: Vec2,
    /// 이보다 멀면 그리지 않음 (m, 0 = 끔)
    pub cull: f32,
    /// 땅속으로 묻는 깊이 (m)
    pub sink: f32,
}

impl Default for FoliageLayer {
    fn default() -> Self {
        Self {
            mesh: MeshSource::Cube { size: 0.5 },
            material: Material3d::default(),
            density: 0.05,
            splat_layer: 0,
            min_weight: 0.5,
            max_slope: 35.0,
            scale: Vec2::new(0.8, 1.2),
            cull: 60.0,
            sink: 0.05,
        }
    }
}

/// 지형 초목 (Unity Terrain Details·Trees, UE Foliage). `Terrain`과 같은 엔티티에. 지형을 고치면 다시 흩뿌린다.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
#[reflect(default)]
pub struct TerrainFoliage {
    /// 종류
    pub layers: Vec<FoliageLayer>,
    /// 시드
    pub seed: u64,
    /// 마지막으로 흩뿌린 상태 (저장하지 않음)
    #[reflect(skip)]
    pub state: FoliageState,
}

/// 흩뿌린 결과.
#[derive(Debug, Clone, Default)]
pub struct FoliageState {
    /// 흩뿌린 지형 편집 횟수 (`None` = 아직)
    pub built: Option<u32>,
    /// 종류마다 개수
    pub counts: Vec<usize>,
}

impl PartialEq for FoliageState {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// 흩뿌린 초목 인스턴스 표시.
#[derive(Component, Debug, Clone, Copy)]
pub struct FoliageInstance {
    /// 지형 엔티티
    pub terrain: Entity,
}

/// 작은 결정적 난수 (splitmix64).
struct Mix(u64);

impl Mix {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        #[expect(clippy::cast_precision_loss, reason = "24비트 난수")]
        let unit = (z >> 40) as f32 / (1u64 << 24) as f32;
        unit
    }
}

/// 한 종류의 자리 (지형 로컬 x, 높이, z, y 회전, 크기). 격자 칸마다 한 번 흔들어 놓는다.
pub(crate) fn scatter(t: &Terrain, layer: &FoliageLayer, seed: u64) -> Vec<(Vec3, f32, f32)> {
    let n = t.data.side;
    if n < 2 || layer.density <= 0.0 {
        return Vec::new();
    }
    let spacing = (1.0 / layer.density).sqrt();
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "칸 수"
    )]
    let (nx, nz) = (
        (t.size.x / spacing).floor() as usize,
        (t.size.y / spacing).floor() as usize,
    );
    let mut rng = Mix(seed);
    let cell = t.cell();
    let max_cos = layer.max_slope.clamp(0.0, 90.0).to_radians().cos();
    let mut out = Vec::new();
    for iz in 0..nz {
        for ix in 0..nx {
            let (jx, jz, keep, turn, size) =
                (rng.next(), rng.next(), rng.next(), rng.next(), rng.next());
            #[expect(clippy::cast_precision_loss, reason = "칸 번호")]
            let (x, z) = ((ix as f32 + jx) * spacing, (iz as f32 + jz) * spacing);
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "정점 번호"
            )]
            let (vx, vz) = (
                ((x / cell.x).round() as usize).min(n - 1),
                ((z / cell.y).round() as usize).min(n - 1),
            );
            let weight = t
                .data
                .splat
                .get(vz * n + vx)
                .map_or(if layer.splat_layer == 0 { 1.0 } else { 0.0 }, |w| {
                    w[layer.splat_layer.min(3) as usize]
                });
            if weight < layer.min_weight || keep > weight {
                continue;
            }
            let (Some(h), Some(hx), Some(hz)) = (
                t.height_at(x, z),
                t.height_at(x + cell.x, z),
                t.height_at(x, z + cell.y),
            ) else {
                continue;
            };
            let normal = Vec3::new(-(hx - h) / cell.x, 1.0, -(hz - h) / cell.y).normalize();
            if normal.y < max_cos {
                continue;
            }
            let scale = layer.scale.x + (layer.scale.y - layer.scale.x) * size;
            out.push((
                Vec3::new(x, h - layer.sink * scale, z),
                turn * std::f32::consts::TAU,
                scale,
            ));
        }
    }
    out
}

fn despawn_instances(world: &mut World, terrain: Entity) {
    let old: Vec<Entity> = world
        .query::<(Entity, &FoliageInstance)>()
        .filter(|(_, f)| f.terrain == terrain)
        .map(|(e, _)| e)
        .collect();
    for e in old {
        world.despawn_recursive(e);
    }
}

/// 지형이 읽혔거나 바뀌었으면 초목을 다시 흩뿌린다 (인스턴스는 지형의 `Transient` 자식).
pub(crate) fn update_foliage(world: &mut World) {
    let found: Vec<(Entity, TerrainFoliage, Terrain)> = world
        .query::<(Entity, &TerrainFoliage, &Terrain)>()
        .filter(|(_, f, t)| t.data.side > 0 && f.state.built != Some(t.data.edits))
        .map(|(e, f, t)| (e, f.clone(), t.clone()))
        .collect();
    for (entity, foliage, terrain) in found {
        despawn_instances(world, entity);
        let mut counts = Vec::new();
        for (i, layer) in foliage.layers.iter().enumerate() {
            let places = scatter(
                &terrain,
                layer,
                foliage.seed ^ (i as u64).wrapping_mul(0xD6E8_FEB8_6659_FD93),
            );
            counts.push(places.len());
            for (at, turn, scale) in places {
                let e = world.spawn((
                    Transform {
                        translation: at.as_dvec3(),
                        rotation: Quat::from_rotation_y(turn),
                        scale: Vec3::splat(scale),
                    },
                    Mesh3d {
                        source: layer.mesh.clone(),
                    },
                    layer.material.clone(),
                    Lod3d {
                        levels: Vec::new(),
                        cull: layer.cull,
                    },
                    FoliageInstance { terrain: entity },
                    Transient,
                ));
                let _ = world.set_parent(e, entity);
            }
        }
        if let Some(f) = world.get_mut::<TerrainFoliage>(entity) {
            f.state = FoliageState {
                built: Some(terrain.data.edits),
                counts,
            };
        }
    }
}

/// 지형 초목 상태: 종류마다 개수, 흩뿌린 편집 횟수. `rebuild: true`면 다음 프레임에 다시 흩뿌린다.
#[derive(Reflect, Default)]
pub struct TerrainFoliageStatus {
    /// 지형 엔티티 (이름, 씬 키, 또는 ID)
    pub entity: String,
    /// 다시 흩뿌리기
    pub rebuild: Option<bool>,
}

impl Command for TerrainFoliageStatus {
    const NAME: &'static str = "terrain.foliage";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let entity = ctx.resolve_entity(&self.entity)?;
        let total = ctx
            .world
            .query::<&FoliageInstance>()
            .filter(|f| f.terrain == entity)
            .count();
        let f = ctx.world.get_mut::<TerrainFoliage>(entity).ok_or_else(|| {
            CommandError::new(
                codes::INVALID_ARGS,
                format!("`{}`에 TerrainFoliage가 없습니다", self.entity),
            )
        })?;
        if self.rebuild == Some(true) {
            f.state.built = None;
        }
        Ok(json!({
            "entity": entity.to_string(),
            "counts": f.state.counts,
            "instances": total,
            "built_for_edits": f.state.built,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TerrainData;

    fn flat(side: usize, splat: [f32; 4]) -> Terrain {
        Terrain {
            size: Vec2::splat(20.0),
            data: TerrainData {
                side,
                heights: vec![0.5; side * side],
                splat: vec![splat; side * side],
                ..TerrainData::default()
            },
            ..Terrain::default()
        }
    }

    #[test]
    fn scatter_follows_density_layer_weight_and_seed() {
        let layer = FoliageLayer {
            density: 1.0,
            ..FoliageLayer::default()
        };
        let grass = flat(21, [1.0, 0.0, 0.0, 0.0]);
        let a = scatter(&grass, &layer, 7);
        assert!(
            (350..=400).contains(&a.len()),
            "20 m × 20 m × 1/m² ≈ 400: {}",
            a.len()
        );
        assert_eq!(a, scatter(&grass, &layer, 7), "같은 시드 = 같은 자리");
        assert_ne!(a, scatter(&grass, &layer, 8));
        assert!(
            a.iter().all(|(p, _, _)| (p.y - 10.0).abs() < 0.2),
            "땅 높이에"
        );
        let dirt = flat(21, [0.0, 1.0, 0.0, 0.0]);
        assert!(
            scatter(&dirt, &layer, 7).is_empty(),
            "다른 레이어 위에는 없음"
        );
    }
}
