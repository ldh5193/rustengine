//! 충돌 층의 칸을 합쳐 정적 콜라이더 엔티티로 만든다.

use engine_ecs::{Entity, World};
use engine_transform::GlobalTransform;
use glam::Vec2;

use crate::{TileCollider, TileShape};

/// 다시 만든 청크의 충돌 (층, 청크, 옛 엔티티, 새 사각형).
pub(crate) type ColliderJob = (
    usize,
    (usize, usize),
    Vec<Entity>,
    Vec<(usize, usize, usize, usize)>,
    Vec<(usize, usize, TileShape)>,
);

pub(crate) fn remove_old_colliders(world: &mut World, map: Entity) {
    let old: Vec<Entity> = world
        .children(map)
        .iter()
        .copied()
        .filter(|c| world.has::<TileCollider>(*c))
        .collect();
    for e in old {
        world.despawn_recursive(e);
    }
}

/// 청크 하나의 콜라이더 재료.
#[cfg_attr(
    not(feature = "physics"),
    expect(dead_code, reason = "physics 기능이 없으면 콜라이더를 만들지 않는다")
)]
pub(crate) struct ChunkColliders<'a> {
    pub(crate) map: Entity,
    pub(crate) global: &'a GlobalTransform,
    pub(crate) tile: Vec2,
    /// 합친 사각형 (x, y, 너비, 높이)
    pub(crate) rects: &'a [(usize, usize, usize, usize)],
    /// 모양 칸
    pub(crate) shaped: &'a [(usize, usize, TileShape)],
    pub(crate) one_way: bool,
    pub(crate) occluders: bool,
}

#[cfg(feature = "physics")]
pub(crate) fn rebuild_colliders(
    world: &mut World,
    old: Vec<Entity>,
    job: &ChunkColliders<'_>,
) -> Vec<Entity> {
    use engine_physics_2d::{Collider, RigidBody};
    use engine_scene::Transient;
    use engine_transform::Transform;
    let ChunkColliders {
        map,
        global,
        tile,
        rects,
        shaped,
        one_way,
        occluders,
    } = *job;
    for e in old {
        world.despawn_recursive(e);
    }
    let (tw, th) = (f64::from(tile.x), f64::from(tile.y));
    let cells = shaped
        .iter()
        .map(|&(x, y, shape)| (x, y, 1, 1, Some(shape)));
    rects
        .iter()
        .map(|&(x, y, w, h)| (x, y, w, h, None))
        .chain(cells)
        .map(|(left, top, width, height, shape)| {
            #[expect(
                clippy::cast_precision_loss,
                reason = "칸 좌표는 f32·f64가 정확히 담는 작은 정수"
            )]
            let (left, top, width, height) = (left as f64, top as f64, width as f64, height as f64);
            let local =
                Transform::from_xyz((left + width / 2.0) * tw, -(top + height / 2.0) * th, 0.0);
            let world_pos = global.translation
                + (global.rotation * (local.translation.as_vec3() * global.scale)).as_dvec3();
            let placed = GlobalTransform {
                translation: world_pos,
                rotation: global.rotation,
                scale: global.scale,
            };
            let collider = world.spawn((
                local,
                placed,
                Collider {
                    one_way,
                    ..shape.map_or_else(
                        || Collider::rect(width * tw, height * th),
                        |s| Collider::polygon(&s.points(tw, th)),
                    )
                },
                RigidBody::fixed(),
                Transient,
                TileCollider,
            ));
            if occluders {
                #[expect(clippy::cast_possible_truncation, reason = "월드 크기")]
                let occluder = match shape {
                    None => engine_graphics::LightOccluder2d {
                        size: Vec2::new((width * tw) as f32, (height * th) as f32),
                        ..engine_graphics::LightOccluder2d::default()
                    },
                    Some(s) => engine_graphics::LightOccluder2d::polygon(
                        s.points(tw, th)
                            .iter()
                            .map(|p| Vec2::new(p.x as f32, p.y as f32))
                            .collect(),
                    ),
                };
                world.insert(collider, occluder);
            }
            // 방금 만든 자식이라 순환이 생길 수 없다.
            let _ = world.set_parent(collider, map);
            collider
        })
        .collect()
}

#[cfg(not(feature = "physics"))]
pub(crate) fn rebuild_colliders(
    world: &mut World,
    old: Vec<Entity>,
    _job: &ChunkColliders<'_>,
) -> Vec<Entity> {
    for e in old {
        world.despawn_recursive(e);
    }
    Vec::new()
}
