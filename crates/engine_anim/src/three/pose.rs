//! 자세 적용: 뼈 트랜스폼 쓰기, 루트 모션, 뼈에 붙이기.

use engine_ecs::{Entity, World};
use engine_graphics::{GltfModel, GltfNodes};
use engine_transform::{DVec3, Transform, Vec3};

use super::{Animator3d, BoneAttachment};
use crate::three::sample::ClipSample;
use crate::three::sample::blended;
use crate::three::sample::resolve;

/// 루트 모션 뼈의 이번 프레임 값.
pub(super) struct RootStep {
    node: usize,
    /// 쉬는 위치
    rest: Vec3,
    /// 지금 위치
    pub(super) cur: Vec3,
    /// 이번 프레임 이동
    pub(super) delta: Vec3,
}

/// 루트 모션 뼈의 이번 프레임 위치와 이동 (한 바퀴 넘어가면 끝까지 + 처음부터).
pub(super) fn root_step(animator: &Animator3d, model: &GltfModel) -> Option<RootStep> {
    if !animator.root_motion {
        return None;
    }
    let node = model
        .nodes
        .iter()
        .position(|n| n.name == animator.root_bone)?;
    let data = &model.nodes[node];
    let rest = data.rest();
    let now = resolve(animator, model, &animator.cache.playing);
    let at = |time: f32| blended(model, &now.samples(model, time), node, rest).0;
    let cur = at(animator.cache.time);
    let delta = match animator.cache.root_last {
        Some(last) if animator.cache.cycled => (at(now.span().0) - last) + (cur - at(0.0)),
        Some(last) => cur - last,
        None => Vec3::ZERO,
    };
    Some(RootStep {
        node,
        rest: rest.0,
        cur,
        delta,
    })
}

/// 뼈를 수평 제자리로 돌리고, 이동을 모델 회전·크기로 월드에 옮겨 맨 위 부모를 움직인다 (캐릭터 컨트롤러면 속도로).
pub(super) fn apply_root_motion(
    world: &mut World,
    entity: Entity,
    nodes: &GltfNodes,
    step: &RootStep,
    #[cfg_attr(
        not(feature = "physics3d"),
        expect(unused_variables, reason = "속도로 옮기는 캐릭터 컨트롤러가 없는 빌드")
    )]
    dt: f32,
) {
    let RootStep {
        node,
        rest,
        cur,
        delta,
    } = *step;
    if let Some(Some(bone)) = nodes.entities.get(node)
        && let Some(t) = world.get_mut::<Transform>(*bone)
    {
        t.translation.x = f64::from(rest.x);
        t.translation.z = f64::from(rest.z);
    }
    let global = world
        .get::<engine_transform::GlobalTransform>(entity)
        .copied()
        .unwrap_or_default();
    let moved = global.rotation * (Vec3::new(delta.x, 0.0, delta.z) * global.scale);
    if let Some(a) = world.get_mut::<Animator3d>(entity) {
        a.cache.root_last = Some(cur);
        a.cache.root_delta = moved;
    }
    let top = world.ancestors(entity).last().unwrap_or(entity);
    #[cfg(feature = "physics3d")]
    if dt > 0.0
        && let Some(c) = world.get_mut::<engine_physics_3d::CharacterController3d>(top)
    {
        c.velocity.x = moved.x / dt;
        c.velocity.z = moved.z / dt;
        return;
    }
    if let Some(t) = world.get_mut::<Transform>(top) {
        t.translation += moved.as_dvec3();
    }
}

pub(super) fn apply_pose(
    world: &mut World,
    model: &GltfModel,
    nodes: &GltfNodes,
    current: &[ClipSample],
    previous: &[ClipSample],
    weight: f32,
) {
    let mut touched: Vec<usize> = Vec::new();
    for &(i, _, _) in current.iter().chain(previous) {
        if let Some(a) = model.animations.get(i) {
            touched.extend(a.channels.iter().map(|c| c.node));
        }
    }
    touched.sort_unstable();
    touched.dedup();
    for node in touched {
        let (Some(data), Some(Some(entity))) = (model.nodes.get(node), nodes.entities.get(node))
        else {
            continue;
        };
        let rest = data.rest();
        let now = blended(model, current, node, rest);
        let (t, r, s) = match previous {
            [_, ..] if weight < 1.0 => {
                let old = blended(model, previous, node, rest);
                (
                    old.0.lerp(now.0, weight),
                    old.1.slerp(now.1, weight),
                    old.2.lerp(now.2, weight),
                )
            }
            _ => now,
        };
        if let Some(transform) = world.get_mut::<Transform>(*entity) {
            transform.translation = DVec3::from(t);
            transform.rotation = r;
            transform.scale = s;
        }
    }
}

/// `BoneAttachment`를 뼈 엔티티의 자식으로 (다시 펼쳐 뼈가 바뀌면 다시 붙인다).
pub(crate) fn attach_to_bones(world: &mut World) {
    let pending: Vec<(Entity, BoneAttachment)> = world
        .query::<(Entity, &BoneAttachment)>()
        .map(|(e, b)| (e, b.clone()))
        .collect();
    for (entity, attachment) in pending {
        let parent = world.parent(entity);
        let model = if attachment.model.is_empty() {
            parent.filter(|p| world.get::<GltfNodes>(*p).is_some())
        } else {
            world
                .query::<(Entity, &engine_ecs::Name, &GltfNodes)>()
                .find(|(_, n, _)| n.as_str() == attachment.model)
                .map(|(e, _, _)| e)
        };
        let Some(bone) = model
            .and_then(|m| world.get::<GltfNodes>(m).cloned())
            .and_then(|nodes| nodes.find(world, &attachment.bone))
        else {
            continue;
        };
        if parent != Some(bone)
            && let Err(error) = world.set_parent(entity, bone)
        {
            tracing::warn!(%error, bone = %attachment.bone, "뼈에 붙일 수 없음");
        }
    }
}
