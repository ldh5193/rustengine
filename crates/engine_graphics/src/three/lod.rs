//! 거리별 상세도 (LOD).

use engine_ecs::Component;
use engine_reflect::Reflect;

use super::mesh::MeshSource;

/// 거리별 메시 하나.
#[derive(Reflect, Debug, Clone, PartialEq, Default)]
#[reflect(default)]
pub struct LodLevel {
    /// 카메라가 이 거리(m)보다 멀면 이 메시
    pub distance: f32,
    /// 메시 출처
    pub source: MeshSource,
}

/// 거리별 메시 (LOD). `Mesh3d`와 함께: 가까우면 `Mesh3d`, `levels`의 거리를 넘을 때마다 그 메시, `cull` 너머는 그리지 않는다.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
#[reflect(default)]
pub struct Lod3d {
    /// 먼 순서로 늘어나는 단계
    pub levels: Vec<LodLevel>,
    /// 이보다 멀면 그리지 않음 (m, 0 = 끔)
    pub cull: f32,
}

impl Lod3d {
    /// 카메라 거리 `distance`에서 쓸 메시 (`None` = 그리지 않음).
    #[must_use]
    pub fn pick<'a>(&'a self, base: &'a MeshSource, distance: f32) -> Option<&'a MeshSource> {
        if self.cull > 0.0 && distance > self.cull {
            return None;
        }
        Some(
            self.levels
                .iter()
                .filter(|l| distance > l.distance)
                .max_by(|a, b| a.distance.total_cmp(&b.distance))
                .map_or(base, |l| &l.source),
        )
    }
}
