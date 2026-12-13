//! 재생 진행: 상태 머신 전이와 클립 시간, 프레임마다 자세 적용.

use engine_asset::Assets;
use engine_ecs::{Entity, World};
use engine_graphics::{GltfModel, GltfNodes};
use engine_time::Time;

use super::Animator3d;
use crate::three::pose::apply_pose;
use crate::three::pose::apply_root_motion;
use crate::three::pose::root_step;
use crate::three::sample::BLEND_PREFIX;
use crate::three::sample::resolve;

/// 상태 머신을 한 번 진행한다 (전이하면 `clip`을 바꾼다).
pub(super) fn step_machine(animator: &mut Animator3d) {
    if !animator.machine.is_on() {
        return;
    }
    if animator.state.is_empty()
        && let Some(start) = animator.machine.start_state()
    {
        animator.state.clone_from(&start.name);
    }
    let next = {
        let a = &*animator;
        a.machine
            .next(
                &a.state,
                |p| a.get(p),
                |t| a.cache.triggers.iter().any(|x| x == t),
                a.cache.cycled,
            )
            .cloned()
    };
    if let Some(transition) = next {
        if !transition.trigger.is_empty() {
            animator.cache.triggers.retain(|t| *t != transition.trigger);
        }
        animator.cache.last_transition = Some((animator.state.clone(), transition.to.clone()));
        animator.state = transition.to;
    }
    if let Some(state) = animator.machine.state(&animator.state) {
        let clip = if state.is_blend() {
            format!("{BLEND_PREFIX}{}", state.name)
        } else {
            state.clip.clone()
        };
        animator.play(&clip);
    }
}

/// 클립 시간을 진행하고 바뀐 클립이면 섞기를 시작한다.
pub(super) fn advance(animator: &mut Animator3d, model: &GltfModel, dt: f32) {
    let speed = animator
        .machine
        .state(&animator.state)
        .map_or(1.0, |s| s.playback_speed(|p| animator.get(p)))
        * animator.speed;
    let cache = &mut animator.cache;
    if cache.playing != animator.clip {
        let old = std::mem::replace(&mut cache.playing, animator.clip.clone());
        if !old.is_empty() && animator.fade > 0.0 {
            cache.previous = Some((old, cache.time));
            cache.fade_left = animator.fade;
            cache.fade_total = animator.fade;
        } else {
            cache.previous = None;
        }
        cache.time = 0.0;
        cache.cycled = false;
        cache.root_last = None;
    }
    cache.cycled = false;
    if !animator.playing {
        return;
    }
    let (span, rate) = resolve(animator, model, &animator.cache.playing).span();
    let before = animator
        .cache
        .previous
        .as_ref()
        .map_or(1.0, |(name, _)| resolve(animator, model, name).span().1);
    let cache = &mut animator.cache;
    cache.time += dt * speed * rate;
    if span > 0.0 && cache.time >= span {
        cache.cycled = true;
        cache.time = if animator.looping {
            cache.time.rem_euclid(span)
        } else {
            span
        };
    }
    if let Some((_, time)) = &mut cache.previous {
        *time += dt * speed * before;
    }
    cache.fade_left -= dt;
    if cache.fade_left <= 0.0 {
        cache.previous = None;
    }
}

/// 모든 `Animator3d`를 진행하고 뼈 `Transform`을 쓴다.
pub(crate) fn animate_3d(world: &mut World) {
    let dt = world.resource::<Time>().map_or(0.0, Time::delta_secs);
    let Some(models) = world.remove_resource::<Assets<GltfModel>>() else {
        return;
    };
    let found: Vec<(Entity, GltfNodes)> = world
        .query::<(Entity, &Animator3d, &GltfNodes)>()
        .map(|(e, _, n)| (e, n.clone()))
        .collect();
    for (entity, nodes) in found {
        let Some(model) = models.get(nodes.asset) else {
            continue;
        };
        let Some(animator) = world.get_mut::<Animator3d>(entity) else {
            continue;
        };
        step_machine(animator);
        advance(animator, model, dt);
        let animator = &*animator;
        let current =
            resolve(animator, model, &animator.cache.playing).samples(model, animator.cache.time);
        let previous = animator
            .cache
            .previous
            .as_ref()
            .map_or_else(Vec::new, |(name, time)| {
                resolve(animator, model, name).samples(model, *time)
            });
        let weight = animator.weight();
        let root = root_step(animator, model);
        apply_pose(world, model, &nodes, &current, &previous, weight);
        if let Some(step) = root {
            apply_root_motion(world, entity, &nodes, &step, dt);
        }
    }
    world.insert_resource(models);
}
