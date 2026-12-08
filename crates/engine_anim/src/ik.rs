//! 두 뼈 IK(팔·다리를 목표 쪽으로 굽힘)와 발 IK(다리를 땅 높이에 맞춤). 애니메이션이 뼈를 쓴 뒤에 돈다.

use engine_command::{Access, Command, CommandContext, CommandError, codes};
use engine_ecs::{Component, Entity, World};
use engine_graphics::GltfNodes;
use engine_reflect::Reflect;
use engine_transform::{DVec3, Quat, Transform, Vec3};
use serde_json::{Value as Json, json};

/// 뼈 사슬 하나: `upper` → `lower` → 끝점 (`lower` 로컬 좌표 `end`).
#[derive(Reflect, Debug, Clone, PartialEq, Default)]
#[reflect(default)]
pub struct IkChain {
    /// 위 뼈 (허벅지·위팔)
    pub upper: String,
    /// 아래 뼈 (정강이·아래팔)
    pub lower: String,
    /// 끝점 (아래 뼈 로컬, 발목·손목)
    pub end: Vec3,
}

/// 두 뼈 IK: 사슬 끝을 `target` 엔티티(비면 `point`) 쪽으로 굽힌다. glTF 모델 엔티티(`GltfNodes`)에 붙인다.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
#[reflect(default)]
pub struct TwoBoneIk3d {
    /// 뼈 사슬
    pub chain: IkChain,
    /// 목표 엔티티 이름 (비면 `point`)
    pub target: String,
    /// 목표 월드 위치
    pub point: DVec3,
    /// 사슬이 거의 곧을 때 가운데 관절이 나갈 쪽 (모델 로컬 방향, 무릎 = 앞 +Z)
    pub pole: Vec3,
    /// 섞는 정도 (0 = 애니메이션 그대로, 1 = 목표에 닿음)
    pub weight: f32,
    /// 마지막 프레임 끝점과 목표 사이 거리 (m, 저장하지 않음)
    #[reflect(skip)]
    pub error: f32,
}

impl Default for TwoBoneIk3d {
    fn default() -> Self {
        Self {
            chain: IkChain::default(),
            target: String::new(),
            point: DVec3::ZERO,
            pole: Vec3::Z,
            weight: 1.0,
            error: 0.0,
        }
    }
}

/// 발 IK: 다리마다 발 아래로 정적 콜라이더 광선을 쏴, 낮은 쪽만큼 `hips`를 내리고 두 뼈 IK로 발을 땅 높이에 맞춘다.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
#[reflect(default)]
pub struct FootIk3d {
    /// 골반 뼈 (내려가는 뼈)
    pub hips: String,
    /// 다리 사슬
    pub legs: Vec<IkChain>,
    /// 골반을 내릴 수 있는 최대 거리 (m)
    pub max_drop: f32,
    /// 발 위 몇 m부터 광선을 쏠지
    pub probe: f32,
    /// 섞는 정도 (0 = 끔)
    pub weight: f32,
    /// 골반 높이 따라가는 빠르기 (1/초)
    pub smoothing: f32,
    /// 실행 중 상태 (저장하지 않음)
    #[reflect(skip)]
    pub state: FootIkState,
}

impl Default for FootIk3d {
    fn default() -> Self {
        Self {
            hips: String::new(),
            legs: Vec::new(),
            max_drop: 0.4,
            probe: 0.6,
            weight: 1.0,
            smoothing: 12.0,
            state: FootIkState::default(),
        }
    }
}

/// `FootIk3d`의 마지막 결과.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FootIkState {
    /// 지금 골반을 내린 거리 (m, 0 이하)
    pub drop: f32,
    /// 다리마다 땅 높이 (못 맞으면 `None`)
    pub ground: Vec<Option<f64>>,
    /// 다리마다 IK 뒤 끝점과 목표 사이 거리 (m)
    pub error: Vec<f32>,
}

/// IK가 바꾼 뼈 기록 (모델 엔티티별). 컴포넌트를 리플렉션으로 바꿔도 잃지 않게 리소스에 둔다.
#[derive(Debug, Default)]
pub struct IkMemory {
    two_bone: std::collections::HashMap<Entity, Touched>,
    foot: std::collections::HashMap<Entity, Touched>,
}

/// 기록을 꺼내 원래대로 돌린다.
fn restore(world: &mut World, foot: bool, entity: Entity) {
    let touched = world.resource_mut::<IkMemory>().and_then(|m| {
        if foot {
            m.foot.remove(&entity)
        } else {
            m.two_bone.remove(&entity)
        }
    });
    if let Some(t) = touched {
        t.restore(world);
    }
}

fn remember(world: &mut World, foot: bool, entity: Entity, touched: Touched) {
    if let Some(m) = world.resource_mut::<IkMemory>() {
        if foot {
            m.foot.insert(entity, touched);
        } else {
            m.two_bone.insert(entity, touched);
        }
    }
}

/// IK가 바꾼 뼈의 (엔티티, 바꾸기 전, 바꾼 뒤) 로컬 `Transform`. 클립이 그 뼈를 다시 쓰지 않았으면 다음 프레임에 원래대로 돌린 뒤 푼다.
#[derive(Debug, Clone, Default, PartialEq)]
struct Touched(Vec<(Entity, Transform, Transform)>);

impl Touched {
    fn restore(&self, world: &mut World) {
        for (entity, before, after) in &self.0 {
            if let Some(t) = world.get_mut::<Transform>(*entity)
                && *t == *after
            {
                *t = *before;
            }
        }
    }

    fn capture(world: &World, entities: &[Entity]) -> Vec<(Entity, Transform)> {
        entities
            .iter()
            .filter_map(|e| world.get::<Transform>(*e).map(|t| (*e, *t)))
            .collect()
    }

    fn record(world: &World, before: Vec<(Entity, Transform)>) -> Self {
        Self(
            before
                .into_iter()
                .filter_map(|(e, b)| world.get::<Transform>(e).map(|a| (e, b, *a)))
                .collect(),
        )
    }
}

/// 월드 위치·회전 (스케일은 1로 본다).
#[derive(Debug, Clone, Copy)]
struct Pose {
    pos: DVec3,
    rot: Quat,
}

fn parent_of(world: &World, entity: Entity) -> Option<Entity> {
    world
        .get::<engine_ecs::ChildOf>(entity)
        .map(engine_ecs::ChildOf::parent)
}

/// 로컬 `Transform`을 부모 쪽으로 곱해 이번 프레임 월드 자세를 구한다.
fn world_pose(world: &World, entity: Entity) -> Pose {
    let mut chain = Vec::new();
    let mut at = Some(entity);
    while let Some(e) = at {
        if let Some(t) = world.get::<Transform>(e) {
            chain.push(*t);
        }
        at = parent_of(world, e);
    }
    let mut pose = Pose {
        pos: DVec3::ZERO,
        rot: Quat::IDENTITY,
    };
    let mut scale = DVec3::ONE;
    for t in chain.iter().rev() {
        pose.pos += pose.rot.as_dquat() * (t.translation * scale);
        pose.rot = (pose.rot * t.rotation).normalize();
        scale *= t.scale.as_dvec3();
    }
    pose
}

struct Bones {
    upper: Entity,
    lower: Entity,
}

fn bones(world: &World, nodes: &GltfNodes, chain: &IkChain) -> Option<Bones> {
    Some(Bones {
        upper: nodes.find(world, &chain.upper)?,
        lower: nodes.find(world, &chain.lower)?,
    })
}

/// 사슬 끝의 지금 월드 위치.
fn end_of(world: &World, bones: &Bones, chain: &IkChain) -> DVec3 {
    let lower = world_pose(world, bones.lower);
    lower.pos + lower.rot.as_dquat() * chain.end.as_dvec3()
}

fn angle_between(a: Vec3, b: Vec3) -> f32 {
    a.normalize_or_zero()
        .dot(b.normalize_or_zero())
        .clamp(-1.0, 1.0)
        .acos()
}

/// 두 뼈 IK를 풀어 두 뼈의 로컬 회전을 바꾼다. 반환: 끝점과 목표 사이 거리.
fn solve(
    world: &mut World,
    bones: &Bones,
    chain: &IkChain,
    target: DVec3,
    pole: Vec3,
    weight: f32,
) -> f32 {
    let a_pose = world_pose(world, bones.upper);
    let b_pose = world_pose(world, bones.lower);
    let a = a_pose.pos;
    let b = b_pose.pos;
    let c = b + b_pose.rot.as_dquat() * chain.end.as_dvec3();
    let target = c.lerp(target, f64::from(weight.clamp(0.0, 1.0)));
    let rel = |p: DVec3| (p - a).as_vec3();
    let (ab, ac, at) = (rel(b), rel(c), rel(target));
    let cb = (c - b).as_vec3();
    let (lab, lcb) = (ab.length(), cb.length());
    if lab < 1e-5 || lcb < 1e-5 {
        return distance(c, target);
    }
    let eps = 1e-3;
    let lat = at.length().clamp(eps, lab + lcb - eps);
    let start_a = angle_between(ac, ab);
    let start_b = angle_between(-ab, cb);
    let swing = angle_between(ac, at);
    let want_a = ((lcb * lcb - lab * lab - lat * lat) / (-2.0 * lab * lat))
        .clamp(-1.0, 1.0)
        .acos();
    let want_b = ((lat * lat - lab * lab - lcb * lcb) / (-2.0 * lab * lcb))
        .clamp(-1.0, 1.0)
        .acos();
    let bend = ac.cross(ab);
    let axis0 = if bend.length() > 0.05 * ac.length() * lab {
        bend.normalize()
    } else {
        ac.cross(pole).try_normalize().unwrap_or(Vec3::X)
    };
    let axis1 = ac.cross(at).try_normalize().unwrap_or(axis0);
    let local = |pose: &Pose, axis: Vec3| pose.rot.inverse() * axis;
    let r0 = Quat::from_axis_angle(local(&a_pose, axis0), want_a - start_a);
    let r1 = Quat::from_axis_angle(local(&b_pose, axis0), want_b - start_b);
    let r2 = Quat::from_axis_angle(local(&a_pose, axis1), swing);
    if let Some(t) = world.get_mut::<Transform>(bones.upper) {
        t.rotation = (t.rotation * r2 * r0).normalize();
    }
    if let Some(t) = world.get_mut::<Transform>(bones.lower) {
        t.rotation = (t.rotation * r1).normalize();
    }
    distance(end_of(world, bones, chain), target)
}

#[expect(clippy::cast_possible_truncation, reason = "뼈 거리 (m)")]
fn distance(a: DVec3, b: DVec3) -> f32 {
    (a - b).length() as f32
}

pub(crate) fn two_bone_ik(world: &mut World) {
    let found: Vec<(Entity, TwoBoneIk3d, GltfNodes)> = world
        .query::<(Entity, &TwoBoneIk3d, &GltfNodes)>()
        .map(|(e, ik, n)| (e, ik.clone(), n.clone()))
        .collect();
    for (entity, ik, nodes) in found {
        restore(world, false, entity);
        if ik.weight <= 0.0 {
            continue;
        }
        let target = if ik.target.is_empty() {
            Some(ik.point)
        } else {
            let found = world
                .query::<(Entity, &engine_ecs::Name)>()
                .find(|(_, n)| n.as_str() == ik.target)
                .map(|(e, _)| e);
            found.map(|e| world_pose(world, e).pos)
        };
        if let (Some(target), Some(b)) = (target, bones(world, &nodes, &ik.chain)) {
            let before = Touched::capture(world, &[b.upper, b.lower]);
            let pole = world_pose(world, entity).rot * ik.pole;
            let error = solve(world, &b, &ik.chain, target, pole, ik.weight);
            let touched = Touched::record(world, before);
            remember(world, false, entity, touched);
            if let Some(c) = world.get_mut::<TwoBoneIk3d>(entity) {
                c.error = error;
            }
        }
    }
}

/// IK 상태: 두 뼈 IK(목표·끝점 오차), 발 IK(골반 내림·다리별 땅 높이·끝점 오차). `x`·`y`·`z`를 주면 두 뼈 IK 목표를 그 월드 위치로.
#[derive(Reflect, Default)]
pub struct Anim3dIk {
    /// 이름, 씬 키, 또는 ID (IK가 붙은 모델 엔티티)
    pub entity: String,
    /// 두 뼈 IK 목표 x
    pub x: Option<f64>,
    /// 목표 y
    pub y: Option<f64>,
    /// 목표 z
    pub z: Option<f64>,
}

impl Command for Anim3dIk {
    const NAME: &'static str = "anim3d.ik";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let entity = ctx.resolve_entity(&self.entity)?;
        if let (Some(x), Some(y), Some(z)) = (self.x, self.y, self.z) {
            let ik = ctx.world.get_mut::<TwoBoneIk3d>(entity).ok_or_else(|| {
                CommandError::new(
                    codes::INVALID_ARGS,
                    format!("`{}`에 TwoBoneIk3d가 없습니다", self.entity),
                )
            })?;
            ik.target.clear();
            ik.point = DVec3::new(x, y, z);
        }
        let two = ctx.world.get::<TwoBoneIk3d>(entity).map(|ik| {
            json!({
                "target": ik.target,
                "point": [ik.point.x, ik.point.y, ik.point.z],
                "weight": ik.weight,
                "error": ik.error,
            })
        });
        let foot = ctx.world.get::<FootIk3d>(entity).map(|ik| {
            json!({
                "drop": ik.state.drop,
                "ground": ik.state.ground,
                "error": ik.state.error,
                "weight": ik.weight,
            })
        });
        if two.is_none() && foot.is_none() {
            return Err(CommandError::new(
                codes::INVALID_ARGS,
                format!("`{}`에 TwoBoneIk3d·FootIk3d가 없습니다", self.entity),
            ));
        }
        Ok(json!({ "entity": entity.to_string(), "two_bone": two, "foot": foot }))
    }
}

/// 발 IK (정적 콜라이더 광선이 필요해 3D 물리와 함께).
#[cfg(feature = "physics3d")]
pub(crate) fn foot_ik(world: &mut World) {
    let dt = world
        .resource::<engine_time::Time>()
        .map_or(0.0, engine_time::Time::delta_secs);
    let found: Vec<(Entity, FootIk3d, GltfNodes)> = world
        .query::<(Entity, &FootIk3d, &GltfNodes)>()
        .map(|(e, ik, n)| (e, ik.clone(), n.clone()))
        .collect();
    for (entity, mut ik, nodes) in found {
        restore(world, true, entity);
        if ik.weight <= 0.0 {
            if let Some(c) = world.get_mut::<FootIk3d>(entity) {
                c.state = FootIkState::default();
            }
            continue;
        }
        let Some(hips) = nodes.find(world, &ik.hips) else {
            continue;
        };
        let legs: Vec<(Bones, IkChain)> = ik
            .legs
            .iter()
            .filter_map(|c| bones(world, &nodes, c).map(|b| (b, c.clone())))
            .collect();
        let model = world_pose(world, entity);
        let root_y = model.pos.y;
        let forward = model.rot * Vec3::Z;
        let mut targets = Vec::new();
        let mut ground = Vec::new();
        let mut lowest = 0.0f64;
        for (b, chain) in &legs {
            let foot = end_of(world, b, chain);
            let height = foot.y - root_y;
            let origin = DVec3::new(foot.x, root_y + f64::from(ik.probe), foot.z);
            let hit = world
                .resource::<engine_physics_3d::PhysicsWorld3d>()
                .and_then(|p| p.raycast_static(origin, Vec3::NEG_Y, ik.probe + ik.max_drop))
                .map(|h| h.point.y);
            let desired = hit.map_or(foot.y, |g| g + height);
            lowest = lowest.min(desired - foot.y);
            ground.push(hit);
            targets.push(DVec3::new(foot.x, desired, foot.z));
        }
        #[expect(clippy::cast_possible_truncation, reason = "골반 높이")]
        let want = (lowest.max(-f64::from(ik.max_drop)) as f32) * ik.weight.clamp(0.0, 1.0);
        let follow = 1.0 - (-ik.smoothing.max(0.0) * dt).exp();
        let drop = if dt > 0.0 && ik.smoothing > 0.0 {
            ik.state.drop + (want - ik.state.drop) * follow
        } else {
            want
        };
        let mut moved = vec![hips];
        moved.extend(legs.iter().flat_map(|(b, _)| [b.upper, b.lower]));
        let before = Touched::capture(world, &moved);
        if let Some(parent) = parent_of(world, hips) {
            let parent_rot = world_pose(world, parent).rot;
            if let Some(t) = world.get_mut::<Transform>(hips) {
                t.translation += (parent_rot.inverse() * Vec3::new(0.0, drop, 0.0)).as_dvec3();
            }
        }
        let error = legs
            .iter()
            .zip(&targets)
            .map(|((b, chain), target)| solve(world, b, chain, *target, forward, ik.weight))
            .collect();
        let touched = Touched::record(world, before);
        remember(world, true, entity, touched);
        ik.state = FootIkState {
            drop,
            ground,
            error,
        };
        if let Some(c) = world.get_mut::<FootIk3d>(entity) {
            c.state = ik.state;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_bone_ik_reaches_a_target_within_reach_and_keeps_bone_lengths() {
        let mut world = World::new();
        let upper = world.spawn((Transform::from_translation(DVec3::new(0.0, 1.0, 0.0)),));
        let lower = world.spawn((Transform::from_translation(DVec3::new(0.0, -0.5, 0.0)),));
        world.set_parent(lower, upper).expect("부모");
        let chain = IkChain {
            end: Vec3::new(0.0, -0.5, 0.0),
            ..IkChain::default()
        };
        let b = Bones { upper, lower };
        let target = DVec3::new(0.3, 0.3, 0.2);
        let error = solve(&mut world, &b, &chain, target, Vec3::Z, 1.0);
        assert!(error < 1e-3, "닿음: {error}");
        let knee = world_pose(&world, lower).pos;
        assert!(((knee - DVec3::new(0.0, 1.0, 0.0)).length() - 0.5).abs() < 1e-4);
        let far = solve(
            &mut world,
            &b,
            &chain,
            DVec3::new(0.0, -2.0, 0.0),
            Vec3::Z,
            1.0,
        );
        assert!(
            (far - 2.0).abs() < 0.01,
            "닿지 않으면 쭉 뻗어 가까이: {far}"
        );
    }
}
