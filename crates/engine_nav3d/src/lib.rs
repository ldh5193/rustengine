//! 3D 길찾기 (M51): 정적 콜라이더에 광선을 쏴 만든 다층 높이 격자 내비메시, A*·시야 다듬기, `NavAgent3d`, `nav3d.*` 명령.

mod commands;
mod mesh;

use engine_app::{App, Plugin, Stage};
use engine_command::CommandAppExt;
use engine_ecs::{Component, Entity, World};
use engine_graphics::{Color, DebugDraw};
use engine_physics_3d::{CharacterController3d, PhysicsWorld3d};
use engine_reflect::Reflect;
use engine_scene::SceneAppExt;
use engine_time::Time;
use engine_transform::{GlobalTransform, Transform};
use glam::{DVec3, Vec3};

pub use commands::{Nav3dBake, Nav3dDebug, Nav3dMove, Nav3dPath, Nav3dStatus};
pub use mesh::{NavData3d, NavPath3d, Span3d};

/// 내비메시 영역. 엔티티 위치 = 영역의 최소 모서리.
/// 정적(고정) 콜라이더만 굽는다 — 동적·키네마틱 몸과 센서는 빠진다.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
#[reflect(default)]
pub struct NavMesh3d {
    /// 영역 크기 (m)
    pub size: Vec3,
    /// 칸 한 변 (m)
    pub cell: f32,
    /// 에이전트 반지름 (m, 벽에서 이만큼 띄움)
    pub agent_radius: f32,
    /// 에이전트 키 (m, 머리 위 빈 공간)
    pub agent_height: f32,
    /// 오를 수 있는 턱 (m)
    pub max_climb: f32,
    /// 걸을 수 있는 최대 경사 (도)
    pub max_slope: f32,
    /// 구운 결과 (저장하지 않음, 시작할 때·`nav3d.bake`로 굽는다)
    #[reflect(skip)]
    pub data: NavData3d,
}

impl Default for NavMesh3d {
    fn default() -> Self {
        Self {
            size: Vec3::new(40.0, 10.0, 40.0),
            cell: 0.25,
            agent_radius: 0.35,
            agent_height: 1.8,
            max_climb: 0.35,
            max_slope: 45.0,
            data: NavData3d::default(),
        }
    }
}

/// 에이전트 상태.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NavStatus3d {
    /// 목표 없음
    #[default]
    Idle,
    /// 길 따라 가는 중
    Moving,
    /// 도착
    Arrived,
    /// 길 없음
    Blocked,
}

/// 내비메시를 따라 목표로 가는 에이전트.
/// `CharacterController3d`가 있으면 그 수평 속도를 정하고, 없으면 `Transform`을 직접 옮긴다.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
#[reflect(default)]
pub struct NavAgent3d {
    /// 목표 (월드, 없으면 멈춤)
    pub target: Option<Vec3>,
    /// 속도 (m/s)
    pub speed: f32,
    /// 도착으로 볼 수평 거리 (m)
    pub arrive: f32,
    /// 다른 에이전트와 띄울 거리 (m, 0 = 피하지 않음)
    pub avoid: f32,
    /// 남은 멈춤 시간 (초): 이 동안 속도를 정하지 않는다 (넉백·기절)
    #[reflect(skip)]
    pub stun: f32,
    /// 상태
    #[reflect(skip)]
    pub status: NavStatus3d,
    /// 남은 점 (월드)
    #[reflect(skip)]
    pub path: Vec<DVec3>,
    /// 길을 찾은 목표와 내비메시 개정
    #[reflect(skip)]
    planned: Option<(Vec3, u32)>,
}

impl Default for NavAgent3d {
    fn default() -> Self {
        Self {
            target: None,
            speed: 3.0,
            arrive: 0.3,
            avoid: 0.8,
            stun: 0.0,
            status: NavStatus3d::Idle,
            path: Vec::new(),
            planned: None,
        }
    }
}

impl NavAgent3d {
    /// 목표로 가게 한다.
    pub fn go(&mut self, target: Vec3) {
        self.target = Some(target);
    }

    /// `seconds` 동안 속도를 정하지 않는다 (그동안 게임이 준 넉백 속도가 남는다).
    pub fn stun(&mut self, seconds: f32) {
        self.stun = self.stun.max(seconds);
    }
}

/// 내비메시 디버그 그리기 (걸을 수 있는 칸·에이전트 길).
#[derive(Debug, Default, Clone, Copy)]
pub struct NavDebug3d {
    /// 켜짐
    pub on: bool,
}

/// 영역 안에 `p`가 있는 첫 구운 내비메시 (엔티티, 최소 모서리).
pub fn navmesh_at(world: &mut World, p: DVec3) -> Option<(Entity, DVec3)> {
    let found: Vec<(Entity, DVec3, Vec3, bool)> = world
        .query::<(Entity, &NavMesh3d, &GlobalTransform)>()
        .map(|(e, n, g)| (e, g.translation, n.size, n.data.baked))
        .collect();
    found
        .into_iter()
        .find(|(_, min, size, baked)| {
            *baked && {
                let d = p - *min;
                d.x >= 0.0 && d.z >= 0.0 && d.x <= f64::from(size.x) && d.z <= f64::from(size.z)
            }
        })
        .map(|(e, min, ..)| (e, min))
}

/// 내비메시를 지금 굽는다. 반환: 걸을 수 있는 칸 수.
pub fn bake_now(world: &mut World, entity: Entity) -> Option<usize> {
    let settings = world.get::<NavMesh3d>(entity)?.clone();
    let min = world
        .get::<GlobalTransform>(entity)
        .map_or(DVec3::ZERO, |g| g.translation);
    let physics = world.resource::<PhysicsWorld3d>()?;
    let source = physics.fixed_signature();
    let start = engine_platform::time::Instant::now();
    let mut data = mesh::bake(&settings, min, &|origin, up, max| {
        let dir = if up { Vec3::Y } else { Vec3::NEG_Y };
        physics
            .raycast_static(origin, dir, max)
            .map(|h| (h.distance, h.normal))
    });
    data.bake_ms = start.elapsed().as_secs_f64() * 1000.0;
    data.revision = settings.data.revision.wrapping_add(1);
    data.source = source;
    let walkable = data.walkable();
    tracing::info!(walkable, ms = data.bake_ms, "내비메시 굽기");
    world.get_mut::<NavMesh3d>(entity)?.data = data;
    Some(walkable)
}

/// 물리가 한 번 돈 뒤, 아직 굽지 않았거나 고정 콜라이더가 바뀐 내비메시를 굽는다.
fn bake_pending(world: &mut World) {
    let Some(source) = world
        .resource::<PhysicsWorld3d>()
        .filter(|p| p.steps() > 0)
        .map(PhysicsWorld3d::fixed_signature)
    else {
        return;
    };
    let pending: Vec<Entity> = world
        .query::<(Entity, &NavMesh3d)>()
        .filter(|(_, n)| !n.data.baked || n.data.source != source)
        .map(|(e, _)| e)
        .collect();
    for entity in pending {
        bake_now(world, entity);
    }
}

/// 월드 두 점 사이 길 (내비메시가 없거나 길이 없으면 `None`).
pub fn find_path(world: &mut World, from: DVec3, to: DVec3) -> Option<NavPath3d> {
    let (entity, min) = navmesh_at(world, from)?;
    let nav = world.get::<NavMesh3d>(entity)?;
    nav.data.find_path(nav, min, from, to)
}

fn plan(world: &mut World, entity: Entity, from: DVec3) {
    let Some(agent) = world.get::<NavAgent3d>(entity).cloned() else {
        return;
    };
    let Some(target) = agent.target else {
        return;
    };
    let revision = navmesh_at(world, from)
        .and_then(|(e, _)| world.get::<NavMesh3d>(e))
        .map_or(0, |n| n.data.revision);
    let path = find_path(world, from, target.as_dvec3());
    if let Some(a) = world.get_mut::<NavAgent3d>(entity) {
        a.planned = Some((target, revision));
        if let Some(p) = path {
            a.path = p.points.into_iter().skip(1).collect();
            a.status = NavStatus3d::Moving;
        } else {
            a.path.clear();
            a.status = NavStatus3d::Blocked;
        }
    }
}

/// 에이전트: 목표·내비메시가 바뀌면 길을 다시 찾고 다음 점으로 간다.
fn move_agents(world: &mut World) {
    let dt = world.resource::<Time>().map_or(0.0, Time::delta_secs);
    let agents: Vec<(Entity, NavAgent3d, DVec3)> = world
        .query::<(Entity, &NavAgent3d, &GlobalTransform)>()
        .map(|(e, a, g)| (e, a.clone(), g.translation))
        .collect();
    let positions: Vec<(Entity, DVec3)> = agents.iter().map(|(e, _, p)| (*e, *p)).collect();
    for (entity, agent, pos) in agents {
        if agent.stun > 0.0 {
            if let Some(a) = world.get_mut::<NavAgent3d>(entity) {
                a.stun = (a.stun - dt).max(0.0);
            }
            continue;
        }
        let Some(target) = agent.target else {
            set_velocity(world, entity, Vec3::ZERO, None);
            if let Some(a) = world.get_mut::<NavAgent3d>(entity) {
                a.status = NavStatus3d::Idle;
                a.path.clear();
                a.planned = None;
            }
            continue;
        };
        let revision = navmesh_at(world, pos)
            .and_then(|(e, _)| world.get::<NavMesh3d>(e))
            .map(|n| n.data.revision);
        if revision.is_some()
            && agent
                .planned
                .is_none_or(|(t, r)| t != target || Some(r) != revision)
        {
            plan(world, entity, pos);
        }
        let Some(agent) = world.get::<NavAgent3d>(entity).cloned() else {
            continue;
        };
        let flat = |v: DVec3| DVec3::new(v.x, 0.0, v.z);
        if flat(target.as_dvec3() - pos).length() <= f64::from(agent.arrive) {
            set_velocity(world, entity, Vec3::ZERO, None);
            if let Some(a) = world.get_mut::<NavAgent3d>(entity) {
                a.status = NavStatus3d::Arrived;
                a.path.clear();
            }
            continue;
        }
        if agent.status != NavStatus3d::Moving {
            set_velocity(world, entity, Vec3::ZERO, None);
            continue;
        }
        let mut path = agent.path.clone();
        while path.len() > 1 && flat(path[0] - pos).length() < 0.25 {
            path.remove(0);
        }
        let Some(next) = path.first().copied() else {
            continue;
        };
        let mut dir = flat(next - pos).normalize_or_zero();
        if agent.avoid > 0.0 {
            for (other, p) in &positions {
                let away = flat(pos - *p);
                let d = away.length();
                if *other != entity && d > 1e-6 && d < f64::from(agent.avoid) {
                    dir += away / d * (1.0 - d / f64::from(agent.avoid));
                }
            }
            dir = dir.normalize_or_zero();
        }
        let velocity = (dir * f64::from(agent.speed)).as_vec3();
        set_velocity(world, entity, velocity, Some((next, dt)));
        if let Some(a) = world.get_mut::<NavAgent3d>(entity) {
            a.path = path;
        }
    }
}

/// 캐릭터면 수평 속도를, 아니면 `Transform`을 다음 점 쪽으로 옮긴다.
fn set_velocity(world: &mut World, entity: Entity, velocity: Vec3, next: Option<(DVec3, f32)>) {
    if let Some(c) = world.get_mut::<CharacterController3d>(entity) {
        c.velocity.x = velocity.x;
        c.velocity.z = velocity.z;
        return;
    }
    let Some((next, dt)) = next else {
        return;
    };
    if let Some(t) = world.get_mut::<Transform>(entity) {
        let step = velocity.as_dvec3() * f64::from(dt);
        t.translation += step;
        let dy = next.y - t.translation.y;
        t.translation.y += dy.clamp(-step.length() - 0.05, step.length() + 0.05);
    }
}

fn draw_debug(world: &mut World) {
    if !world.resource::<NavDebug3d>().is_some_and(|d| d.on) {
        return;
    }
    let mut lines: Vec<(DVec3, DVec3, Color)> = Vec::new();
    let navs: Vec<(NavMesh3d, DVec3)> = world
        .query::<(&NavMesh3d, &GlobalTransform)>()
        .map(|(n, g)| (n.clone(), g.translation))
        .collect();
    for (nav, min) in &navs {
        lines.extend(
            nav.data
                .edges(nav, *min, 20_000)
                .into_iter()
                .map(|(a, b)| (a, b, Color::rgba(0.2, 0.6, 1.0, 1.0))),
        );
    }
    let paths: Vec<(DVec3, Vec<DVec3>)> = world
        .query::<(&NavAgent3d, &GlobalTransform)>()
        .map(|(a, g)| (g.translation, a.path.clone()))
        .collect();
    for (pos, path) in paths {
        let mut prev = pos + DVec3::Y * 0.1;
        for p in path {
            let p = p + DVec3::Y * 0.1;
            lines.push((prev, p, Color::GREEN));
            prev = p;
        }
    }
    if let Some(draw) = world.resource_mut::<DebugDraw>() {
        for (a, b, c) in lines {
            draw.line3(a, b, c);
        }
    }
}

/// 3D 길찾기 기능 (`physics3d` 필요).
pub struct Nav3dPlugin;

impl Plugin for Nav3dPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(NavDebug3d::default());
        app.register_component::<NavMesh3d>()
            .register_component::<NavAgent3d>()
            .register_command::<Nav3dBake>()
            .register_command::<Nav3dPath>()
            .register_command::<Nav3dMove>()
            .register_command::<Nav3dStatus>()
            .register_command::<Nav3dDebug>()
            .add_systems(Stage::Update, bake_pending)
            .add_systems(Stage::Update, move_agents)
            .add_systems(Stage::PostUpdate, draw_debug);
    }
}

#[cfg(test)]
mod tests;
