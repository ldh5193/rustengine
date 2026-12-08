//! 3D 스켈레탈 애니메이션: glTF 클립 재생·크로스페이드·상태 머신(`AnimMachine` 공유), 뼈에 붙이기.

use engine_asset::Assets;
use engine_command::{Access, Command, CommandContext, CommandError, codes};
use engine_ecs::{Component, Entity, World};
use engine_graphics::{ChannelPath, GltfAnimation, GltfModel, GltfNodes};
use engine_reflect::Reflect;
use engine_time::Time;
use engine_transform::{DVec3, Quat, Transform, Vec3};
use serde_json::{Value as Json, json};

use crate::{AnimMachine, AnimParam};

/// glTF 모델(`GltfScene`과 같은 엔티티)의 뼈를 클립대로 움직인다. 상태 머신이 있으면 상태가 클립을 정한다.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
#[reflect(default)]
pub struct Animator3d {
    /// 재생할 클립 (glTF 애니메이션 이름). 바꾸면 `fade`초 동안 섞으며 넘어간다
    pub clip: String,
    /// 재생 속도 배율
    pub speed: f32,
    /// 재생 중
    pub playing: bool,
    /// 끝나면 처음부터
    pub looping: bool,
    /// 클립을 바꿀 때 섞는 시간 (초)
    pub fade: f32,
    /// 상태 머신 (상태의 `clip` = glTF 애니메이션 이름, 비면 `clip`만 재생)
    pub machine: AnimMachine,
    /// 상태 머신의 지금 상태 (비우면 처음 상태)
    pub state: String,
    /// 매개변수 값 (없는 것은 머신 기본값)
    pub params: Vec<AnimParam>,
    /// 루트 모션: `root_bone`의 수평 이동을 엔티티(맨 위 부모) 이동으로 옮긴다 (뼈는 제자리)
    pub root_motion: bool,
    /// 루트 모션 뼈 이름 (골반 등)
    pub root_bone: String,
    /// 실행 중 상태 (저장하지 않음)
    #[reflect(skip)]
    pub cache: Animator3dCache,
}

impl Default for Animator3d {
    fn default() -> Self {
        Self {
            clip: String::new(),
            speed: 1.0,
            playing: true,
            looping: true,
            fade: 0.2,
            machine: AnimMachine::default(),
            state: String::new(),
            params: Vec::new(),
            root_motion: false,
            root_bone: String::new(),
            cache: Animator3dCache::default(),
        }
    }
}

/// `Animator3d`의 실행 중 상태.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Animator3dCache {
    /// 지금 재생 중인 클립과 시간
    pub playing: String,
    /// 지금 클립 시간 (초)
    pub time: f32,
    /// 섞여 나가는 이전 클립과 그 시간
    pub previous: Option<(String, f32)>,
    /// 섞기 남은 시간
    pub fade_left: f32,
    /// 섞기 전체 시간
    pub fade_total: f32,
    /// 이번 프레임까지 한 바퀴 이상 돌았거나 끝났다
    pub cycled: bool,
    /// 켜진 트리거
    pub triggers: Vec<String>,
    /// 마지막 전이 (출발, 도착)
    pub last_transition: Option<(String, String)>,
    /// 루트 모션: 지난 프레임 뿌리 뼈 위치 (클립 기준)
    pub root_last: Option<Vec3>,
    /// 루트 모션: 이번 프레임 월드 이동
    pub root_delta: Vec3,
}

impl Animator3d {
    /// 클립을 재생한다 (`fade`초 동안 섞음).
    #[must_use]
    pub fn playing(clip: &str) -> Self {
        Self {
            clip: clip.to_owned(),
            ..Self::default()
        }
    }

    /// 다른 클립으로 바꾼다 (같으면 그대로).
    pub fn play(&mut self, clip: &str) {
        if self.clip != clip {
            clip.clone_into(&mut self.clip);
        }
    }

    /// 매개변수를 정한다.
    pub fn set(&mut self, name: &str, value: f32) {
        match self.params.iter_mut().find(|p| p.name == name) {
            Some(p) => p.value = value,
            None => self.params.push(AnimParam {
                name: name.to_owned(),
                value,
            }),
        }
    }

    /// 매개변수 값 (없으면 머신 기본값, 그것도 없으면 0).
    #[must_use]
    pub fn get(&self, name: &str) -> f32 {
        self.params
            .iter()
            .find(|p| p.name == name)
            .map(|p| p.value)
            .or_else(|| self.machine.default_param(name))
            .unwrap_or(0.0)
    }

    /// 트리거를 켠다 (전이에 쓰이면 꺼진다).
    pub fn trigger(&mut self, name: &str) {
        if !self.cache.triggers.iter().any(|t| t == name) {
            self.cache.triggers.push(name.to_owned());
        }
    }

    /// 지금 클립의 섞기 가중치 (1 = 지금 클립만).
    #[must_use]
    pub fn weight(&self) -> f32 {
        if self.cache.previous.is_none() || self.cache.fade_total <= 0.0 {
            1.0
        } else {
            1.0 - self.cache.fade_left / self.cache.fade_total
        }
    }
}

/// 이 엔티티를 glTF 모델(이름 `model`인 엔티티, 비면 부모)의 뼈 `bone`의 자식으로 붙인다 (손에 든 무기 등).
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
#[reflect(default)]
pub struct BoneAttachment {
    /// `GltfScene`이 붙은 엔티티의 이름 (비면 부모)
    pub model: String,
    /// 뼈(노드) 이름
    pub bone: String,
}

type Pose = (Vec3, Quat, Vec3);

/// 클립 하나의 `node` 값 (`rest`에서 시작, 그 노드를 움직이는 채널만 덮음).
fn sample(clip: &GltfAnimation, node: usize, time: f32, rest: Pose) -> Pose {
    let (mut pos, mut rot, mut scale) = rest;
    for channel in clip.channels.iter().filter(|c| c.node == node) {
        let times = &channel.times;
        let next = times.partition_point(|k| *k <= time);
        let (from, to, frac) = if next == 0 {
            (0, 0, 0.0)
        } else if next >= times.len() {
            (times.len() - 1, times.len() - 1, 0.0)
        } else {
            let (t0, t1) = (times[next - 1], times[next]);
            let frac = if channel.step || t1 <= t0 {
                0.0
            } else {
                (time - t0) / (t1 - t0)
            };
            (next - 1, next, frac)
        };
        let (va, vb) = (channel.values[from], channel.values[to]);
        let lerp3 = || Vec3::new(va[0], va[1], va[2]).lerp(Vec3::new(vb[0], vb[1], vb[2]), frac);
        match channel.path {
            ChannelPath::Translation => pos = lerp3(),
            ChannelPath::Scale => scale = lerp3(),
            ChannelPath::Rotation => {
                rot = Quat::from_array(va)
                    .normalize()
                    .slerp(Quat::from_array(vb).normalize(), frac);
            }
        }
    }
    (pos, rot, scale)
}

fn clip_index(model: &GltfModel, name: &str) -> Option<usize> {
    model.animations.iter().position(|a| a.name == name)
}

/// 상태 머신을 한 번 진행한다 (전이하면 `clip`을 바꾼다).
fn step_machine(animator: &mut Animator3d) {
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

/// (glTF 클립 번호, 그 클립 안 시간, 가중치).
type ClipSample = (usize, f32, f32);

/// 블렌드 상태를 재생할 때의 클립 이름 머리 (`@상태`).
pub const BLEND_PREFIX: char = '@';

/// 재생 이름이 가리키는 glTF 클립과 가중치. 블렌드면 시간은 0..1 위상.
struct Resolved {
    clips: Vec<(usize, f32)>,
    phase: bool,
    duration: f32,
}

impl Resolved {
    /// (시간 단위 한 바퀴, 초당 시간 진행 배율)
    fn span(&self) -> (f32, f32) {
        if self.phase {
            (
                1.0,
                if self.duration > 0.0 {
                    1.0 / self.duration
                } else {
                    0.0
                },
            )
        } else {
            (self.duration, 1.0)
        }
    }

    /// 클립마다 (번호, 그 클립 안 시간, 가중치).
    fn samples(&self, model: &GltfModel, time: f32) -> Vec<ClipSample> {
        self.clips
            .iter()
            .map(|&(i, w)| {
                let t = if self.phase {
                    time * model.animations.get(i).map_or(0.0, |c| c.duration)
                } else {
                    time
                };
                (i, t, w)
            })
            .collect()
    }
}

/// `@상태`의 블렌드 가중치 (클립 이름, 가중치). 블렌드가 아니면 `None`.
fn blend_weights<'a>(animator: &'a Animator3d, name: &str) -> Option<Vec<(&'a str, f32)>> {
    let state = name
        .strip_prefix(BLEND_PREFIX)
        .and_then(|s| animator.machine.state(s))
        .filter(|s| s.is_blend())?;
    Some(state.weights_xy(
        animator.get(&state.blend_param),
        animator.get(&state.blend_param_y),
    ))
}

fn resolve(animator: &Animator3d, model: &GltfModel, name: &str) -> Resolved {
    let duration = |i: usize| model.animations.get(i).map_or(0.0, |c| c.duration);
    if let Some(weights) = blend_weights(animator, name) {
        let clips: Vec<(usize, f32)> = weights
            .into_iter()
            .filter_map(|(c, w)| clip_index(model, c).map(|i| (i, w)))
            .collect();
        let total: f32 = clips.iter().map(|(_, w)| w).sum();
        let clips: Vec<(usize, f32)> = if total > 0.0 {
            clips.into_iter().map(|(i, w)| (i, w / total)).collect()
        } else {
            Vec::new()
        };
        let duration = clips.iter().map(|&(i, w)| duration(i) * w).sum();
        return Resolved {
            clips,
            phase: true,
            duration,
        };
    }
    let index = clip_index(model, name);
    Resolved {
        clips: index.map_or_else(Vec::new, |i| vec![(i, 1.0)]),
        phase: false,
        duration: index.map_or(0.0, duration),
    }
}

/// 클립 시간을 진행하고 바뀐 클립이면 섞기를 시작한다. 반환: 지금 클립의 재생 속도.
fn advance(animator: &mut Animator3d, model: &GltfModel, dt: f32) {
    let speed = animator.machine.state(&animator.state).map_or(1.0, |s| {
        let param = if s.speed_param.is_empty() {
            1.0
        } else {
            animator.get(&s.speed_param)
        };
        s.speed.max(0.0) * param
    }) * animator.speed;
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
        apply_pose(world, model, &nodes, (&current, &previous), weight);
        if let Some((node, rest, cur, delta)) = root {
            apply_root_motion(world, entity, &nodes, (node, rest, cur, delta), dt);
        }
    }
    world.insert_resource(models);
}

/// 여러 클립 자세의 가중 평균 (회전은 같은 반구로 맞춘 뒤 정규화).
fn blended(model: &GltfModel, set: &[ClipSample], node: usize, rest: Pose) -> Pose {
    let mut translation = Vec3::ZERO;
    let mut scale = Vec3::ZERO;
    let mut rotation = glam::Vec4::ZERO;
    let mut reference: Option<Quat> = None;
    let mut total = 0.0;
    for &(i, time, w) in set {
        let Some(clip) = model.animations.get(i) else {
            continue;
        };
        let (t, r, s) = sample(clip, node, time, rest);
        let first = *reference.get_or_insert(r);
        let r = if first.dot(r) < 0.0 { -r } else { r };
        translation += t * w;
        scale += s * w;
        rotation += glam::Vec4::from(r) * w;
        total += w;
    }
    if total <= 0.0 {
        return rest;
    }
    (
        translation / total,
        Quat::from_vec4(rotation).normalize(),
        scale / total,
    )
}

/// 루트 모션 뼈의 이번 프레임 위치와 이동 (한 바퀴 넘어가면 끝까지 + 처음부터). (노드, 쉬는 위치, 지금, 이동)
fn root_step(animator: &Animator3d, model: &GltfModel) -> Option<(usize, Vec3, Vec3, Vec3)> {
    if !animator.root_motion {
        return None;
    }
    let node = model
        .nodes
        .iter()
        .position(|n| n.name == animator.root_bone)?;
    let data = &model.nodes[node];
    let rest = (
        Vec3::from(data.translation),
        Quat::from_array(data.rotation),
        Vec3::from(data.scale),
    );
    let now = resolve(animator, model, &animator.cache.playing);
    let at = |time: f32| blended(model, &now.samples(model, time), node, rest).0;
    let cur = at(animator.cache.time);
    let delta = match animator.cache.root_last {
        Some(last) if animator.cache.cycled => (at(now.span().0) - last) + (cur - at(0.0)),
        Some(last) => cur - last,
        None => Vec3::ZERO,
    };
    Some((node, rest.0, cur, delta))
}

/// 뼈를 수평 제자리로 돌리고, 이동을 모델 회전·크기로 월드에 옮겨 맨 위 부모를 움직인다 (캐릭터 컨트롤러면 속도로).
fn apply_root_motion(
    world: &mut World,
    entity: Entity,
    nodes: &GltfNodes,
    (node, rest, cur, delta): (usize, Vec3, Vec3, Vec3),
    dt: f32,
) {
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
    let mut top = entity;
    while let Some(parent) = world_parent(world, top) {
        top = parent;
    }
    #[cfg(feature = "physics3d")]
    if dt > 0.0
        && let Some(c) = world.get_mut::<engine_physics_3d::CharacterController3d>(top)
    {
        c.velocity.x = moved.x / dt;
        c.velocity.z = moved.z / dt;
        return;
    }
    let _ = dt;
    if let Some(t) = world.get_mut::<Transform>(top) {
        t.translation += moved.as_dvec3();
    }
}

fn apply_pose(
    world: &mut World,
    model: &GltfModel,
    nodes: &GltfNodes,
    (current, previous): (&[ClipSample], &[ClipSample]),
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
        let rest = (
            Vec3::from(data.translation),
            Quat::from_array(data.rotation),
            Vec3::from(data.scale),
        );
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
        let parent = world_parent(world, entity);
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

fn world_parent(world: &World, entity: Entity) -> Option<Entity> {
    world
        .get::<engine_ecs::ChildOf>(entity)
        .map(engine_ecs::ChildOf::parent)
}

/// 3D 애니메이터 상태: 상태·클립·시간·섞기 가중치·매개변수, `bone`을 주면 그 뼈의 월드 위치.
#[derive(Reflect, Default)]
pub struct Anim3dStatus {
    /// 이름, 씬 키, 또는 ID (`Animator3d`가 붙은 엔티티)
    pub entity: String,
    /// 위치를 볼 뼈 이름
    pub bone: Option<String>,
}

impl Command for Anim3dStatus {
    const NAME: &'static str = "anim3d.status";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let entity = ctx.resolve_entity(&self.entity)?;
        let a = ctx
            .world
            .get::<Animator3d>(entity)
            .cloned()
            .ok_or_else(|| missing(&self.entity))?;
        let nodes = ctx.world.get::<GltfNodes>(entity).cloned();
        let clips: Vec<Json> = nodes
            .as_ref()
            .and_then(|n| {
                ctx.world
                    .resource::<Assets<GltfModel>>()
                    .and_then(|m| m.get(n.asset))
            })
            .map_or_else(Vec::new, |m| {
                m.animations
                    .iter()
                    .map(|c| json!({ "name": c.name, "duration": c.duration }))
                    .collect()
            });
        let bone = self.bone.as_deref().and_then(|name| {
            let e = nodes.as_ref()?.find(ctx.world, name)?;
            let g = ctx.world.get::<engine_transform::GlobalTransform>(e)?;
            Some(json!([g.translation.x, g.translation.y, g.translation.z]))
        });
        Ok(json!({
            "entity": entity.to_string(),
            "clip": a.cache.playing,
            "time": a.cache.time,
            "weight": a.weight(),
            "fading_from": a.cache.previous.as_ref().map(|(c, _)| c.clone()),
            "root_delta": a.root_motion.then_some([a.cache.root_delta.x, a.cache.root_delta.y, a.cache.root_delta.z]),
            "blend": blend_weights(&a, &a.cache.playing).map(|w| {
                w.into_iter()
                    .map(|(clip, weight)| json!({ "clip": clip, "weight": weight }))
                    .collect::<Vec<_>>()
            }),
            "state": a.state,
            "params": a.params.iter().map(|p| json!({ "name": p.name, "value": p.value })).collect::<Vec<_>>(),
            "triggers": a.cache.triggers,
            "last_transition": a.cache.last_transition,
            "clips": clips,
            "loaded": nodes.is_some(),
            "bone": bone,
        }))
    }
}

/// 3D 애니메이터 매개변수를 정한다 (`value`를 빼면 트리거).
#[derive(Reflect, Default)]
pub struct Anim3dSet {
    /// 이름, 씬 키, 또는 ID
    pub entity: String,
    /// 매개변수·트리거 이름
    pub param: String,
    /// 값 (빼면 트리거)
    pub value: Option<f32>,
}

impl Command for Anim3dSet {
    const NAME: &'static str = "anim3d.set";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let entity = ctx.resolve_entity(&self.entity)?;
        let a = ctx
            .world
            .get_mut::<Animator3d>(entity)
            .ok_or_else(|| missing(&self.entity))?;
        match self.value {
            Some(v) => a.set(&self.param, v),
            None => a.trigger(&self.param),
        }
        Ok(json!({ "entity": entity.to_string(), "param": self.param, "value": self.value }))
    }
}

/// 3D 클립을 재생한다 (상태 머신이 있으면 다음 프레임에 상태가 이긴다).
#[derive(Reflect, Default)]
pub struct Anim3dPlay {
    /// 이름, 씬 키, 또는 ID
    pub entity: String,
    /// glTF 애니메이션 이름
    pub clip: String,
    /// 섞는 시간 (초)
    pub fade: Option<f32>,
    /// 재생 속도 배율
    pub speed: Option<f32>,
}

impl Command for Anim3dPlay {
    const NAME: &'static str = "anim3d.play";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let entity = ctx.resolve_entity(&self.entity)?;
        let a = ctx
            .world
            .get_mut::<Animator3d>(entity)
            .ok_or_else(|| missing(&self.entity))?;
        if let Some(fade) = self.fade {
            a.fade = fade;
        }
        if let Some(speed) = self.speed {
            a.speed = speed;
        }
        a.play(&self.clip);
        a.playing = true;
        Ok(json!({ "entity": entity.to_string(), "clip": self.clip }))
    }
}

fn missing(entity: &str) -> CommandError {
    CommandError::new(
        codes::INVALID_VALUE,
        format!("`{entity}`에 Animator3d가 없습니다"),
    )
    .hint("glTF 모델(`GltfScene`)이 붙은 엔티티에 `Animator3d`를 붙이세요")
}

#[cfg(test)]
mod tests {
    use engine_graphics::GltfChannel;

    use super::*;
    use crate::{AnimState, AnimTransition, Compare, Condition};

    fn clip(name: &str, duration: f32, angle: f32) -> GltfAnimation {
        let (s, c) = (angle * 0.5).sin_cos();
        GltfAnimation {
            name: name.to_owned(),
            duration,
            channels: vec![
                GltfChannel {
                    node: 0,
                    path: ChannelPath::Rotation,
                    times: vec![0.0, duration],
                    values: vec![[0.0, 0.0, 0.0, 1.0], [s, 0.0, 0.0, c]],
                    step: false,
                },
                GltfChannel {
                    node: 0,
                    path: ChannelPath::Translation,
                    times: vec![0.0, duration],
                    values: vec![[0.0; 4], [0.0, 2.0, 0.0, 0.0]],
                    step: true,
                },
            ],
        }
    }

    fn model() -> GltfModel {
        GltfModel {
            animations: vec![clip("Idle", 2.0, 0.0), clip("Walk", 1.0, 1.0)],
            ..GltfModel::default()
        }
    }

    #[test]
    fn sampling_interpolates_rotations_and_holds_step_keys() {
        let rest = (Vec3::ZERO, Quat::IDENTITY, Vec3::ONE);
        let (t, r, _) = sample(&clip("Walk", 1.0, 1.0), 0, 0.5, rest);
        assert!(
            (r.to_axis_angle().1 - 0.5).abs() < 1e-4,
            "반 지점 = 반 각도"
        );
        assert_eq!(t, Vec3::ZERO, "계단 키는 다음 키 전까지 앞 값");
        let (t, ..) = sample(&clip("Walk", 1.0, 1.0), 0, 1.0, rest);
        assert_eq!(t.y, 2.0);
        let (_, r, _) = sample(&clip("Walk", 1.0, 1.0), 7, 0.5, rest);
        assert_eq!(r, Quat::IDENTITY, "채널이 없는 노드는 쉬는 자세");
    }

    #[test]
    fn changing_clips_crossfades_over_fade_seconds() {
        let model = model();
        let mut a = Animator3d {
            fade: 0.5,
            ..Animator3d::playing("Idle")
        };
        advance(&mut a, &model, 0.25);
        a.play("Walk");
        advance(&mut a, &model, 0.25);
        assert_eq!(
            a.cache.previous.as_ref().map(|p| p.0.as_str()),
            Some("Idle")
        );
        assert!((a.weight() - 0.5).abs() < 1e-4, "반 섞임: {}", a.weight());
        advance(&mut a, &model, 0.3);
        assert!(a.cache.previous.is_none() && (a.weight() - 1.0).abs() < 1e-6);
        advance(&mut a, &model, 0.5);
        assert!(a.cache.cycled, "1초 클립이 한 바퀴 돎");
        assert!(a.cache.time < 0.2, "반복하면 처음으로: {}", a.cache.time);
    }

    #[test]
    fn machine_follows_params_triggers_and_returns_after_one_cycle() {
        let model = model();
        let when = |op, value| {
            vec![Condition {
                param: "speed".into(),
                op,
                value,
            }]
        };
        let mut a = Animator3d {
            fade: 0.0,
            machine: AnimMachine {
                triggers: vec!["wave".into()],
                states: vec![
                    AnimState {
                        name: "idle".into(),
                        clip: "Idle".into(),
                        ..AnimState::default()
                    },
                    AnimState {
                        name: "walk".into(),
                        clip: "Walk".into(),
                        ..AnimState::default()
                    },
                    AnimState {
                        name: "wave".into(),
                        clip: "Walk".into(),
                        ..AnimState::default()
                    },
                ],
                transitions: vec![
                    AnimTransition {
                        from: "*".into(),
                        to: "wave".into(),
                        trigger: "wave".into(),
                        ..AnimTransition::default()
                    },
                    AnimTransition {
                        from: "wave".into(),
                        to: "idle".into(),
                        on_end: true,
                        ..AnimTransition::default()
                    },
                    AnimTransition {
                        from: "idle".into(),
                        to: "walk".into(),
                        when: when(Compare::Greater, 0.1),
                        ..AnimTransition::default()
                    },
                ],
                ..AnimMachine::default()
            },
            ..Animator3d::default()
        };
        let tick = |a: &mut Animator3d, dt| {
            step_machine(a);
            advance(a, &model, dt);
        };
        tick(&mut a, 0.1);
        assert_eq!(
            (a.state.as_str(), a.cache.playing.as_str()),
            ("idle", "Idle")
        );
        a.set("speed", 1.0);
        tick(&mut a, 0.1);
        assert_eq!(
            (a.state.as_str(), a.cache.playing.as_str()),
            ("walk", "Walk")
        );
        a.trigger("wave");
        a.set("speed", 0.0);
        tick(&mut a, 0.1);
        assert_eq!(a.state, "wave");
        assert!(a.cache.triggers.is_empty(), "쓴 트리거는 꺼진다");
        for _ in 0..10 {
            tick(&mut a, 0.1);
        }
        tick(&mut a, 0.1);
        assert_eq!(a.state, "idle", "한 바퀴 뒤 돌아옴");
    }

    #[test]
    fn blend_state_mixes_neighbor_clips_in_phase() {
        let model = model();
        let mut a = Animator3d {
            fade: 0.0,
            machine: AnimMachine {
                params: vec![AnimParam {
                    name: "speed".into(),
                    value: 0.0,
                }],
                states: vec![AnimState {
                    name: "move".into(),
                    blend: vec![
                        crate::BlendClip {
                            clip: "Idle".into(),
                            at: 0.0,
                        },
                        crate::BlendClip {
                            clip: "Walk".into(),
                            at: 2.0,
                        },
                    ],
                    blend_param: "speed".into(),
                    ..AnimState::default()
                }],
                ..AnimMachine::default()
            },
            ..Animator3d::default()
        };
        a.set("speed", 1.0);
        step_machine(&mut a);
        advance(&mut a, &model, 0.75);
        assert_eq!(a.cache.playing, "@move");
        assert!(
            (a.cache.time - 0.5).abs() < 1e-4,
            "Idle 2초·Walk 1초를 반씩 = 1.5초 한 바퀴, 0.75초면 위상 0.5: {}",
            a.cache.time
        );
        let current = resolve(&a, &model, &a.cache.playing).samples(&model, a.cache.time);
        let rest = (Vec3::ZERO, Quat::IDENTITY, Vec3::ONE);
        let (_, r, _) = blended(&model, &current, 0, rest);
        assert!(
            (r.to_axis_angle().1 - 0.25).abs() < 1e-3,
            "Idle 0° · Walk 위상 0.5 = 0.5 rad 반씩 → 0.25 rad: {}",
            r.to_axis_angle().1
        );
    }

    #[test]
    fn root_motion_moves_by_the_clip_even_across_a_loop() {
        let walk = GltfAnimation {
            name: "Forward".into(),
            duration: 1.0,
            channels: vec![GltfChannel {
                node: 0,
                path: ChannelPath::Translation,
                times: vec![0.0, 1.0],
                values: vec![[0.0, 0.9, 0.0, 0.0], [0.0, 0.9, 1.0, 0.0]],
                step: false,
            }],
        };
        let model = GltfModel {
            nodes: vec![engine_graphics::GltfNode {
                name: "Hips".into(),
                translation: [0.0, 0.9, 0.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                scale: [1.0, 1.0, 1.0],
                mesh: None,
                skin: None,
                children: Vec::new(),
            }],
            animations: vec![walk],
            ..GltfModel::default()
        };
        let mut a = Animator3d {
            root_motion: true,
            root_bone: "Hips".into(),
            ..Animator3d::playing("Forward")
        };
        let mut moved = 0.0;
        for _ in 0..3 {
            advance(&mut a, &model, 0.4);
            let (_, _, cur, delta) = root_step(&a, &model).expect("루트 모션");
            a.cache.root_last = Some(cur);
            moved += delta.z;
        }
        assert!(
            (moved - 0.8).abs() < 1e-4,
            "첫 프레임은 기준만, 그 뒤 0.4 × 2 (한 바퀴 넘김 포함): {moved}"
        );
    }
}
