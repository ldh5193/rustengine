//! 에디터 지형 붓 (M50): 선택한 지형을 뷰포트에서 끌어 높이기·낮추기·평평하게·칠하기. 저장(Ctrl+S)할 때 높이·스플랫 PNG도 쓴다.

use engine_ecs::{Entity, World};
use engine_terrain::Terrain;
use engine_transform::GlobalTransform;
use glam::DVec3;

/// 붓 방식.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TerrainMode {
    /// 높이기
    #[default]
    Raise,
    /// 낮추기
    Lower,
    /// 붓질을 시작한 높이로 평평하게
    Flatten,
    /// 레이어 칠하기
    Paint,
}

impl TerrainMode {
    /// 명령 문자열 → 방식.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "raise" => Self::Raise,
            "lower" => Self::Lower,
            "flatten" => Self::Flatten,
            "paint" => Self::Paint,
            _ => return None,
        })
    }
}

/// 지형 붓 설정.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TerrainBrush {
    /// 반지름 (m)
    pub radius: f32,
    /// 한 번(한 프레임)에 바꾸는 높이 (m) 또는 칠하기 세기
    pub amount: f32,
    /// 칠할 레이어
    pub layer: usize,
    /// 평평하게 붓질의 목표 높이 (m, 붓질 시작에 정함)
    pub flatten_to: Option<f32>,
}

impl Default for TerrainBrush {
    fn default() -> Self {
        Self {
            radius: 5.0,
            amount: 0.2,
            layer: 0,
            flatten_to: None,
        }
    }
}

/// 월드 점에 붓을 한 번 쓴다. 반환: 바뀐 정점 수 (지형이 아니거나 밖이면 0).
pub fn apply(
    world: &mut World,
    entity: Entity,
    mode: TerrainMode,
    point: DVec3,
    brush: &mut TerrainBrush,
) -> usize {
    let origin = world
        .get::<GlobalTransform>(entity)
        .map_or(DVec3::ZERO, |g| g.translation);
    #[expect(clippy::cast_possible_truncation, reason = "지형 로컬 좌표")]
    let at = ((point.x - origin.x) as f32, (point.z - origin.z) as f32);
    let Some(t) = world.get_mut::<Terrain>(entity) else {
        return 0;
    };
    if t.data.side == 0 {
        return 0;
    }
    let scale = t.height.max(1e-4);
    match mode {
        TerrainMode::Raise | TerrainMode::Lower => {
            let sign = if mode == TerrainMode::Raise {
                1.0
            } else {
                -1.0
            };
            let delta = sign * brush.amount / scale;
            t.brush(at, brush.radius, |h, w| h + delta * w)
        }
        TerrainMode::Flatten => {
            let target = *brush
                .flatten_to
                .get_or_insert_with(|| t.height_at(at.0, at.1).unwrap_or(0.0))
                / scale;
            t.brush(at, brush.radius, |h, w| h + (target - h) * w)
        }
        TerrainMode::Paint => t.paint(at, brush.radius, brush.layer, brush.amount.clamp(0.0, 1.0)),
    }
}
