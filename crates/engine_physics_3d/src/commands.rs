//! `physics3d.*` 명령: 사람(콘솔)과 AI(MCP)가 3D 물리를 조사하는 도구. 2D `physics.*`와 같은 모양.
//!
//! 질의는 마지막 물리 틱의 상태를 본다 (멈춘 상태면 지금 화면과 같다).

use std::collections::BTreeMap;

use engine_command::{Access, Command, CommandContext, CommandError, Json, codes, json};
use engine_ecs::{Entity, Name, World};
use engine_reflect::Reflect;
use engine_scene::{TypeRegistry, WorldState, capture_state, restore_state};
use glam::{DVec3, Vec3};

use crate::{Collision3d, PhysicsSettings3d, PhysicsState3d, PhysicsWorld3d, Shape3d};

fn name_of(world: &World, entity: Entity) -> Json {
    world
        .get::<Name>(entity)
        .map_or(Json::Null, |n| Json::from(n.as_str()))
}

fn physics<'a>(ctx: &'a CommandContext<'_>) -> Result<&'a PhysicsWorld3d, CommandError> {
    ctx.world.resource::<PhysicsWorld3d>().ok_or_else(|| {
        CommandError::new(
            codes::INTERNAL,
            "PhysicsWorld3d가 없습니다 (Physics3dPlugin 필요)",
        )
    })
}

fn v3(v: Vec3) -> Json {
    json!([v.x, v.y, v.z])
}

fn d3(v: DVec3) -> Json {
    json!([v.x, v.y, v.z])
}

fn contact_json(world: &World, c: &Collision3d) -> Json {
    json!({
        "a": c.a.to_string(), "a_name": name_of(world, c.a),
        "b": c.b.to_string(), "b_name": name_of(world, c.b),
        "normal": v3(c.normal), "point": d3(c.point), "depth": c.depth,
        "sensor": c.sensor, "impact_speed": c.impact_speed,
    })
}

/// 3D 광선을 쏴서 처음 닿는 콜라이더를 찾는다 (UE `LineTraceByChannel`). 마지막 물리 틱 기준.
#[derive(Reflect, Default)]
pub struct Physics3dRaycast {
    /// 출발 x (m)
    x: f64,
    /// 출발 y
    y: f64,
    /// 출발 z
    z: f64,
    /// 방향 x (길이는 상관없음)
    dx: f32,
    /// 방향 y
    dy: f32,
    /// 방향 z
    dz: f32,
    /// 최대 거리 (기본 1000 m)
    max: Option<f32>,
    /// 볼 레이어 비트 (기본 전부)
    mask: Option<u32>,
}

impl Command for Physics3dRaycast {
    const NAME: &'static str = "physics3d.raycast";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let hit = physics(ctx)?.raycast(
            DVec3::new(self.x, self.y, self.z),
            Vec3::new(self.dx, self.dy, self.dz),
            self.max.unwrap_or(1000.0),
            self.mask.unwrap_or(u32::MAX),
        );
        Ok(json!({ "hit": hit.map(|hit| json!({
            "entity": hit.entity.to_string(), "name": name_of(ctx.world, hit.entity),
            "distance": hit.distance, "point": d3(hit.point), "normal": v3(hit.normal),
        })) }))
    }
}

/// 구와 겹치는 3D 콜라이더 목록 (UE `OverlapMultiByChannel`). 마지막 물리 틱 기준.
#[derive(Reflect, Default)]
pub struct Physics3dOverlap {
    /// 중심 x (m)
    x: f64,
    /// 중심 y
    y: f64,
    /// 중심 z
    z: f64,
    /// 반지름 (m)
    r: f32,
    /// 볼 레이어 비트 (기본 전부)
    mask: Option<u32>,
}

impl Command for Physics3dOverlap {
    const NAME: &'static str = "physics3d.overlap";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let found = physics(ctx)?.overlap_sphere(
            DVec3::new(self.x, self.y, self.z),
            self.r,
            self.mask.unwrap_or(u32::MAX),
        );
        let list: Vec<Json> = found
            .iter()
            .map(|&e| json!({ "entity": e.to_string(), "name": name_of(ctx.world, e) }))
            .collect();
        Ok(json!({ "entities": list }))
    }
}

/// 지금 닿아 있는 3D 쌍과 통계. `entity`를 주면 그 엔티티의 모양·종류·질량·잠듦·접촉만.
#[derive(Reflect, Default)]
pub struct Physics3dContacts {
    /// 이름, 씬 키, 또는 ID (없으면 전체)
    entity: Option<String>,
}

impl Command for Physics3dContacts {
    const NAME: &'static str = "physics3d.contacts";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let target = self
            .entity
            .as_deref()
            .map(|e| ctx.resolve_entity(e))
            .transpose()?;
        let physics = physics(ctx)?;
        let world = &*ctx.world;
        let contacts: Vec<Json> = physics
            .contacts()
            .iter()
            .filter(|c| target.is_none_or(|t| c.other(t).is_some()))
            .map(|c| contact_json(world, c))
            .collect();
        let mut result = json!({
            "steps": physics.steps(),
            "bodies": physics.body_count(),
            "awake_bodies": physics.awake_bodies(),
            "contacts": contacts,
        });
        if let Some(target) = target {
            let wire = physics.wires().into_iter().find(|w| w.entity == target);
            result["body"] = wire.map_or(Json::Null, |w| {
                let shape = match w.shape {
                    Shape3d::Ball { radius } => json!({ "ball": { "radius": radius } }),
                    Shape3d::Cuboid { half } => json!({ "cuboid": { "half": v3(half) } }),
                    Shape3d::Capsule {
                        half_height,
                        radius,
                    } => json!({ "capsule": { "half_height": half_height, "radius": radius } }),
                    Shape3d::Cylinder {
                        half_height,
                        radius,
                    } => json!({ "cylinder": { "half_height": half_height, "radius": radius } }),
                };
                json!({
                    "shape": shape, "center": d3(w.center),
                    "kind": format!("{:?}", physics.kind_of(target).unwrap_or_default()),
                    "mass": physics.mass(target), "sleeping": physics.is_sleeping(target),
                    "sensor": w.sensor,
                })
            });
            if result["body"].is_null() {
                result["hint"] = json!(
                    "이 엔티티는 마지막 물리 틱에 3D 콜라이더가 없었습니다 (Collider3d + Transform 필요, 일시정지면 time.step으로 한 틱 진행)"
                );
            }
        }
        Ok(result)
    }
}

/// 3D 콜라이더(초록·센서 하늘색·잠듦 회색)와 접촉점·법선(빨강)을 디버그 선으로 그린다 (UE `show collision`).
#[derive(Reflect, Default)]
pub struct Physics3dDebug {
    /// 켜기·끄기 (없으면 뒤집기)
    colliders: Option<bool>,
}

impl Command for Physics3dDebug {
    const NAME: &'static str = "physics3d.debug";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let settings = ctx
            .world
            .resource_mut::<PhysicsSettings3d>()
            .ok_or_else(|| {
                CommandError::new(
                    codes::INTERNAL,
                    "PhysicsSettings3d가 없습니다 (Physics3dPlugin 필요)",
                )
            })?;
        settings.debug_colliders = self.colliders.unwrap_or(!settings.debug_colliders);
        Ok(json!({ "colliders": settings.debug_colliders }))
    }
}

/// `physics3d.snapshot`이 저장한 상태들 (이름 → 월드 컴포넌트, 3D 물리 내부 상태, 저장한 프레임).
#[derive(Debug, Default)]
pub struct SavedStates3d(pub BTreeMap<String, (WorldState, PhysicsState3d, u64)>);

fn frame_of(world: &World) -> u64 {
    world
        .resource::<engine_time::Time>()
        .map_or(0, engine_time::Time::frame)
}

/// 3D 시뮬레이션 상태를 메모리에 저장한다: 등록된 컴포넌트 전체 + rapier 내부 상태 (되감기).
/// `physics3d.restore`로 되돌리면 같은 입력에서 비트 단위로 같은 결과가 나온다.
#[derive(Reflect, Default)]
pub struct Physics3dSnapshot {
    /// 저장 이름 (기본 "default")
    name: Option<String>,
}

impl Command for Physics3dSnapshot {
    const NAME: &'static str = "physics3d.snapshot";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let name = self.name.unwrap_or_else(|| "default".to_owned());
        let world = &mut *ctx.world;
        let registry = world.resource::<TypeRegistry>().ok_or_else(|| {
            CommandError::new(
                codes::INTERNAL,
                "TypeRegistry가 없습니다 (ScenePlugin 필요)",
            )
        })?;
        let state = capture_state(world, registry);
        let physics = world
            .resource::<PhysicsWorld3d>()
            .map_or_else(PhysicsState3d::default, PhysicsWorld3d::save_state);
        let frame = frame_of(world);
        let entities = state.len();
        world
            .resource_mut::<SavedStates3d>()
            .ok_or_else(|| {
                CommandError::new(
                    codes::INTERNAL,
                    "SavedStates3d가 없습니다 (Physics3dPlugin 필요)",
                )
            })?
            .0
            .insert(name.clone(), (state, physics, frame));
        Ok(json!({ "name": name, "frame": frame, "entities": entities }))
    }
}

/// `physics3d.snapshot`으로 저장한 상태로 되돌린다. 저장 뒤에 생긴 엔티티는 지우고, 지워졌던 엔티티는 되살리지 못한다(`lost`).
#[derive(Reflect, Default)]
pub struct Physics3dRestore {
    /// 저장 이름 (기본 "default")
    name: Option<String>,
}

impl Command for Physics3dRestore {
    const NAME: &'static str = "physics3d.restore";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let name = self.name.unwrap_or_else(|| "default".to_owned());
        let world = &mut *ctx.world;
        let Some((state, physics, frame)) = world
            .resource::<SavedStates3d>()
            .and_then(|s| s.0.get(&name))
            .cloned()
        else {
            return Err(CommandError::new(
                codes::SNAPSHOT_NOT_FOUND,
                format!("저장된 상태 `{name}`이 없습니다"),
            )
            .hint("먼저 physics3d.snapshot {\"name\": ...}"));
        };
        let Some(registry) = world.remove_resource::<TypeRegistry>() else {
            return Err(CommandError::new(
                codes::INTERNAL,
                "TypeRegistry가 없습니다",
            ));
        };
        let report = restore_state(world, &registry, &state);
        world.insert_resource(registry);
        if let Some(world_physics) = world.resource_mut::<PhysicsWorld3d>() {
            world_physics.restore_state(&physics);
        }
        Ok(json!({
            "name": name, "saved_frame": frame, "restored": report.restored,
            "despawned": report.despawned, "lost": report.lost,
        }))
    }
}
