//! 궤적 리본: 움직이는 엔티티의 위치와 로컬 +Y 끝점을 시간마다 기록해, 지나간 자리를 뒤로 갈수록 옅어지는 띠로 그린다 (칼 궤적·흔적).

use std::collections::VecDeque;

use engine_asset::{AssetId, Assets, Image, ImageSettings};
use engine_ecs::{Component, Entity, World};
use engine_graphics::{
    AlphaMode3d, Color, GeneratedMeshes, Material3d, Mesh3d, MeshData, MeshSource,
};
use engine_reflect::Reflect;
use engine_scene::Transient;
use engine_time::Time;
use engine_transform::{DVec3, GlobalTransform, Transform, Vec3};

/// 궤적 리본 (UE Niagara Ribbon, Unity Trail Renderer). 엔티티 위치(뿌리)와 로컬 +Y로 `width`만큼 간 끝점 사이의 띠.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
#[reflect(default)]
pub struct Trail3d {
    /// 남는 시간 (초)
    pub duration: f32,
    /// 띠 폭 (로컬 +Y 쪽, m)
    pub width: f32,
    /// 색 (알파 = 진하기, 뒤로 갈수록 0)
    pub color: Color,
    /// 밝기 (cd/m², 스스로 빛남)
    pub brightness: f32,
    /// 새 점을 남기는 중 (끄면 남은 띠만 사라진다)
    pub emitting: bool,
    /// 실행 중 상태 (저장하지 않음)
    #[reflect(skip)]
    pub state: TrailState,
}

impl Default for Trail3d {
    fn default() -> Self {
        Self {
            duration: 0.3,
            width: 1.0,
            color: Color::WHITE,
            brightness: 2000.0,
            emitting: true,
            state: TrailState::default(),
        }
    }
}

/// 기록한 점 (시각, 뿌리, 끝)과 그리는 엔티티.
#[derive(Debug, Clone, Default)]
pub struct TrailState {
    /// (시각, 뿌리, 끝) 오래된 것부터
    pub points: VecDeque<(f64, DVec3, DVec3)>,
    /// 띠 메시 엔티티
    pub mesh: Option<Entity>,
}

impl PartialEq for TrailState {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

fn fade_texture() -> AssetId {
    AssetId::from_uid("trail3d#fade")
}

fn mesh_key(entity: Entity) -> u64 {
    entity.to_bits() ^ 0x7A11_7A11_7A11_7A11
}

/// 띠 메시 (점 사이 사각형, u = 나이 비율 → 옅어짐 텍스처). 위치는 `anchor` 기준.
fn ribbon(
    points: &VecDeque<(f64, DVec3, DVec3)>,
    now: f64,
    duration: f32,
    anchor: DVec3,
) -> MeshData {
    let mut mesh = MeshData::default();
    for (time, base, tip) in points {
        #[expect(clippy::cast_possible_truncation, reason = "나이 비율")]
        let u = ((now - time) as f32 / duration.max(1e-3)).clamp(0.0, 1.0);
        for (p, v) in [(base, 0.0), (tip, 1.0)] {
            mesh.positions.push((*p - anchor).as_vec3().to_array());
            mesh.normals.push([0.0, 1.0, 0.0]);
            mesh.uvs.push([u, v]);
        }
    }
    for k in 0..points.len().saturating_sub(1) {
        let i = u32::try_from(k * 2).unwrap_or(0);
        mesh.indices
            .extend_from_slice(&[i, i + 1, i + 2, i + 1, i + 3, i + 2]);
    }
    mesh
}

/// 궤적 점을 남기고 띠 메시를 다시 만든다.
pub(crate) fn update_trails(world: &mut World) {
    let now = world.resource::<Time>().map_or(0.0, Time::elapsed_secs);
    if world.query::<&Trail3d>().next().is_none() {
        return;
    }
    if let Some(images) = world.resource_mut::<Assets<Image>>()
        && images.get(fade_texture()).is_none()
    {
        let rgba: Vec<u8> = (0..64u32)
            .flat_map(|i| {
                let a = u8::try_from(255 - i * 255 / 63).unwrap_or(0);
                [255, 255, 255, a]
            })
            .collect();
        images.insert(
            fade_texture(),
            Image {
                width: 64,
                height: 1,
                rgba: rgba.into(),
                settings: ImageSettings::default(),
                version: 1,
            },
        );
    }
    let found: Vec<(Entity, Trail3d, GlobalTransform)> = world
        .query::<(Entity, &Trail3d, &GlobalTransform)>()
        .map(|(e, t, g)| (e, t.clone(), *g))
        .collect();
    for (entity, mut trail, global) in found {
        let duration = f64::from(trail.duration.max(1e-3));
        if trail.emitting {
            let tip = global.translation
                + (global.rotation * Vec3::Y * trail.width * global.scale.y).as_dvec3();
            trail.state.points.push_back((now, global.translation, tip));
        }
        while trail
            .state
            .points
            .front()
            .is_some_and(|(t, ..)| now - t > duration)
        {
            trail.state.points.pop_front();
        }
        if trail.state.points.len() < 2 {
            if let Some(mesh) = trail.state.mesh.take() {
                world.despawn(mesh);
            }
        } else {
            let anchor = trail.state.points.back().map_or(DVec3::ZERO, |p| p.1);
            let key = mesh_key(entity);
            let data = ribbon(&trail.state.points, now, trail.duration, anchor);
            if let Some(meshes) = world.resource_mut::<GeneratedMeshes>() {
                meshes.set(key, data, Some(fade_texture().0));
            }
            let c = trail.color;
            let material = Material3d {
                base_color: Color::rgba(
                    c.r * trail.brightness,
                    c.g * trail.brightness,
                    c.b * trail.brightness,
                    c.a,
                ),
                unlit: true,
                double_sided: true,
                alpha_mode: AlphaMode3d::Blend,
                ..Material3d::default()
            };
            match trail.state.mesh {
                Some(mesh) if world.contains(mesh) => {
                    if let Some(t) = world.get_mut::<Transform>(mesh) {
                        t.translation = anchor;
                    }
                    if let Some(m) = world.get_mut::<Material3d>(mesh) {
                        *m = material;
                    }
                }
                _ => {
                    trail.state.mesh = Some(world.spawn((
                        engine_ecs::Name::new("Trail"),
                        Transform::from_translation(anchor),
                        Mesh3d {
                            source: MeshSource::Generated { key },
                        },
                        material,
                        Transient,
                    )));
                }
            }
        }
        if let Some(t) = world.get_mut::<Trail3d>(entity) {
            t.state = trail.state;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ribbon_has_two_vertices_per_point_and_fades_with_age() {
        let points: VecDeque<(f64, DVec3, DVec3)> = (0..4)
            .map(|i| {
                (
                    f64::from(i) * 0.1,
                    DVec3::new(f64::from(i), 0.0, 0.0),
                    DVec3::new(f64::from(i), 1.0, 0.0),
                )
            })
            .collect();
        let mesh = ribbon(&points, 0.3, 0.3, DVec3::new(3.0, 0.0, 0.0));
        assert_eq!(mesh.positions.len(), 8);
        assert_eq!(mesh.indices.len(), 18, "점 사이 세 칸 × 삼각형 둘");
        assert!(
            (mesh.uvs[0][0] - 1.0).abs() < 1e-5,
            "가장 오래된 점 = 끝까지 옅음"
        );
        assert!(mesh.uvs[6][0].abs() < 1e-5, "새 점 = 진함");
        assert_eq!(mesh.positions[6], [0.0, 0.0, 0.0], "기준점 = 새 뿌리");
    }
}
