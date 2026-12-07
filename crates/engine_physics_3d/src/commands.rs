//! `physics3d.*` 명령: 3D 물리 조사 (마지막 물리 틱 기준).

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

/// 3D 광선을 쏴서 처음 닿는 콜라이더를 찾는다.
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

/// 구와 겹치는 3D 콜라이더 목록.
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
                    Shape3d::ConvexHull { points } => {
                        json!({ "convex": { "points": points.len() } })
                    }
                    Shape3d::HeightField { rows, cols, .. } => {
                        json!({ "heightfield": { "rows": rows, "cols": cols } })
                    }
                    Shape3d::TriMesh { indices, .. } => {
                        json!({ "trimesh": { "triangles": indices.len() / 3 } })
                    }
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

/// 3D 콜라이더와 접촉점·법선을 디버그 선으로 그린다.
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

/// `physics3d.snapshot`이 저장한 상태들.
#[derive(Debug, Default)]
pub struct SavedStates3d(pub BTreeMap<String, (WorldState, PhysicsState3d, u64)>);

fn frame_of(world: &World) -> u64 {
    world
        .resource::<engine_time::Time>()
        .map_or(0, engine_time::Time::frame)
}

/// 3D 시뮬레이션 상태(등록된 컴포넌트 + rapier 내부 상태)를 메모리에 저장한다 (되감기).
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

/// `physics3d.snapshot`으로 저장한 상태로 되돌린다. 저장 뒤에 생긴 엔티티는 지운다.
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

/// 3D 캐릭터 상태: 바닥·벽·천장·밟은 물체·경사·속도·점프 대기.
#[derive(Reflect, Default)]
pub struct Physics3dCharacter {
    /// 이름, 씬 키, 또는 ID
    entity: String,
}

impl Command for Physics3dCharacter {
    const NAME: &'static str = "physics3d.character";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let entity = ctx.resolve_entity(&self.entity)?;
        let c = ctx
            .world
            .get::<crate::CharacterController3d>(entity)
            .cloned()
            .ok_or_else(|| {
                CommandError::new(
                    codes::INVALID_VALUE,
                    format!("`{}`에 CharacterController3d가 없습니다", self.entity),
                )
            })?;
        let s = c.state;
        let slope = s.ground_normal.angle_between(Vec3::Y).to_degrees();
        let position = ctx
            .world
            .get::<engine_transform::Transform>(entity)
            .map_or(DVec3::ZERO, |t| t.translation);
        Ok(json!({
            "entity": entity.to_string(),
            "position": d3(position),
            "velocity": v3(c.velocity),
            "grounded": s.grounded, "just_landed": s.just_landed, "on_wall": s.on_wall,
            "on_ceiling": s.on_ceiling, "sliding": s.sliding,
            "ground": s.ground.map(|g| g.to_string()),
            "ground_name": s.ground.map_or(Json::Null, |g| name_of(ctx.world, g)),
            "slope_degrees": if s.grounded { slope } else { 0.0 },
            "wall_normal": v3(s.wall_normal),
            "since_ground": c.timers.since_ground.min(1.0e6),
            "jump_pending": c.timers.jump.map(|(speed, left)| json!({ "speed": speed, "left": left })),
        }))
    }
}

/// 3D 관절 목록: 엔티티·종류·두 고정점 사이 거리(오차).
#[derive(Reflect, Default)]
pub struct Physics3dJoints {}

impl Command for Physics3dJoints {
    const NAME: &'static str = "physics3d.joints";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let list: Vec<Json> = physics(ctx)?
            .joint_report()
            .into_iter()
            .map(|(e, kind, gap)| {
                json!({ "entity": e.to_string(), "name": name_of(ctx.world, e), "kind": kind, "gap": gap })
            })
            .collect();
        Ok(json!({ "joints": list }))
    }
}

/// 3인칭 카메라 상태: 대상·각도·원하는 거리·실제 거리(벽에 막힘).
#[derive(Reflect, Default)]
pub struct Camera3dStatus {
    /// 카메라 엔티티 (빼면 첫 `CameraFollow3d`)
    entity: Option<String>,
}

impl Command for Camera3dStatus {
    const NAME: &'static str = "camera3d.status";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let entity = match &self.entity {
            Some(e) => ctx.resolve_entity(e)?,
            None => ctx
                .world
                .query::<(Entity, &crate::CameraFollow3d)>()
                .map(|(e, _)| e)
                .next()
                .ok_or_else(|| {
                    CommandError::new(codes::INVALID_VALUE, "CameraFollow3d가 없습니다")
                })?,
        };
        let c = ctx
            .world
            .get::<crate::CameraFollow3d>(entity)
            .cloned()
            .ok_or_else(|| CommandError::new(codes::INVALID_VALUE, "CameraFollow3d가 없습니다"))?;
        let position = ctx
            .world
            .get::<engine_transform::Transform>(entity)
            .map_or(DVec3::ZERO, |t| t.translation);
        Ok(json!({
            "entity": entity.to_string(), "target": c.target,
            "yaw": c.yaw, "pitch": c.pitch, "distance": c.distance,
            "actual_distance": c.cache.actual, "blocked": c.cache.blocked,
            "position": d3(position), "pivot": c.cache.pivot.map(d3),
        }))
    }
}
