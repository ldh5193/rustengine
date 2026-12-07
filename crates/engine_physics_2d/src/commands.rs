//! `physics.*` 명령: 2D 물리 조사 (마지막 물리 틱 기준).

use std::collections::BTreeMap;

use engine_command::{Access, Command, CommandContext, CommandError, Json, codes, json};
use engine_ecs::{Entity, Name, World};
use engine_reflect::Reflect;
use engine_scene::{TypeRegistry, WorldState, capture_state, restore_state};
use glam::DVec2;

use crate::{Collision, PhysicsSettings, PhysicsState, PhysicsWorld, WorldShape};

fn name_of(world: &World, entity: Entity) -> Json {
    world
        .get::<Name>(entity)
        .map_or(Json::Null, |n| Json::from(n.as_str()))
}

fn physics<'a>(ctx: &'a CommandContext<'_>) -> Result<&'a PhysicsWorld, CommandError> {
    ctx.world.resource::<PhysicsWorld>().ok_or_else(|| {
        CommandError::new(
            codes::INTERNAL,
            "PhysicsWorld가 없습니다 (PhysicsPlugin 필요)",
        )
    })
}

fn vec(v: DVec2) -> Json {
    json!([v.x, v.y])
}

fn contact_json(world: &World, c: &Collision) -> Json {
    json!({
        "a": c.a.to_string(), "a_name": name_of(world, c.a),
        "b": c.b.to_string(), "b_name": name_of(world, c.b),
        "normal": vec(c.normal), "depth": c.depth, "point": vec(c.point), "sensor": c.sensor,
    })
}

/// 광선을 쏴서 처음 닿는 콜라이더를 찾는다.
#[derive(Reflect, Default)]
pub struct PhysicsRaycast {
    /// 출발 x
    x: f64,
    /// 출발 y
    y: f64,
    /// 방향 x (길이는 상관없음)
    dx: f64,
    /// 방향 y
    dy: f64,
    /// 최대 거리 (기본 10000)
    max: Option<f64>,
    /// 볼 레이어 비트 (기본 전부)
    mask: Option<u32>,
    /// 센서도 맞히는가 (기본 true)
    sensors: Option<bool>,
    /// 지나칠 엔티티 (이름·씬 키·ID, 보통 쏘는 자신)
    exclude: Option<String>,
}

impl Command for PhysicsRaycast {
    const NAME: &'static str = "physics.raycast";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let exclude = self
            .exclude
            .as_deref()
            .map(|e| ctx.resolve_entity(e))
            .transpose()?;
        let filter = crate::RayFilter {
            mask: self.mask.unwrap_or(u32::MAX),
            sensors: self.sensors.unwrap_or(true),
            exclude,
        };
        let hit = physics(ctx)?.raycast_filtered(
            DVec2::new(self.x, self.y),
            DVec2::new(self.dx, self.dy),
            self.max.unwrap_or(10_000.0),
            &filter,
        );
        Ok(json!({ "hit": hit.map(|(entity, hit)| json!({
            "entity": entity.to_string(), "name": name_of(ctx.world, entity),
            "distance": hit.distance, "point": vec(hit.point), "normal": vec(hit.normal),
        })) }))
    }
}

/// 원과 겹치는 콜라이더 목록.
#[derive(Reflect, Default)]
pub struct PhysicsOverlap {
    /// 중심 x
    x: f64,
    /// 중심 y
    y: f64,
    /// 반지름
    r: f64,
    /// 볼 레이어 비트 (기본 전부)
    mask: Option<u32>,
}

impl Command for PhysicsOverlap {
    const NAME: &'static str = "physics.overlap";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let found = physics(ctx)?.overlap_circle(
            DVec2::new(self.x, self.y),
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

/// 지금 닿아 있는 쌍과 물체 정보. `entity`를 주면 그 엔티티의 콜라이더·레이어·접촉만.
#[derive(Reflect, Default)]
pub struct PhysicsContacts {
    /// 이름, 씬 키, 또는 ID (없으면 전체)
    entity: Option<String>,
}

impl Command for PhysicsContacts {
    const NAME: &'static str = "physics.contacts";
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
            "bodies": physics.bodies().len(),
            "candidate_pairs": physics.candidate_pairs(),
            "awake_bodies": physics.awake_bodies(),
            "solved_contacts": physics.solved_contacts(),
            "contacts": contacts,
        });
        if let Some(target) = target {
            let body = physics.bodies().iter().find(|b| b.entity == target);
            result["body"] = body.map_or(Json::Null, |b| {
                let shape = match b.shape {
                    WorldShape::Circle { center, radius } => {
                        json!({ "circle": { "center": vec(center), "radius": radius } })
                    }
                    WorldShape::Box { center, axis, half } => {
                        json!({ "box": { "center": vec(center), "axis": vec(axis), "half": vec(half) } })
                    }
                    WorldShape::Capsule { a, b, radius } => {
                        json!({ "capsule": { "a": vec(a), "b": vec(b), "radius": radius } })
                    }
                    WorldShape::Polygon { poly } => {
                        json!({ "polygon": poly.vertices().iter().map(|p| vec(*p)).collect::<Vec<_>>() })
                    }
                };
                json!({ "shape": shape, "layers": b.layers, "mask": b.mask, "sensor": b.sensor })
            });
            if body.is_none() {
                result["hint"] = json!(
                    "이 엔티티는 마지막 물리 틱에 콜라이더가 없었습니다 (Collider + Transform 필요, 일시정지면 time.step으로 한 틱 진행)"
                );
            }
        }
        Ok(result)
    }
}

/// 콜라이더와 접촉점·법선을 디버그 선으로 그린다.
#[derive(Reflect, Default)]
pub struct PhysicsDebug {
    /// 켜기·끄기 (없으면 뒤집기)
    colliders: Option<bool>,
}

impl Command for PhysicsDebug {
    const NAME: &'static str = "physics.debug";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let settings = ctx.world.resource_mut::<PhysicsSettings>().ok_or_else(|| {
            CommandError::new(
                codes::INTERNAL,
                "PhysicsSettings가 없습니다 (PhysicsPlugin 필요)",
            )
        })?;
        settings.debug_colliders = self.colliders.unwrap_or(!settings.debug_colliders);
        Ok(json!({ "colliders": settings.debug_colliders }))
    }
}

/// `physics.snapshot`이 저장한 상태들.
#[derive(Debug, Default)]
pub struct SavedStates(pub BTreeMap<String, (WorldState, PhysicsState, u64)>);

fn frame_of(world: &World) -> u64 {
    world
        .resource::<engine_time::Time>()
        .map_or(0, engine_time::Time::frame)
}

/// 시뮬레이션 상태(등록된 컴포넌트 + 물리 내부 상태)를 메모리에 저장한다 (되감기).
#[derive(Reflect, Default)]
pub struct PhysicsSnapshot {
    /// 저장 이름 (기본 "default")
    name: Option<String>,
}

impl Command for PhysicsSnapshot {
    const NAME: &'static str = "physics.snapshot";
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
            .resource::<PhysicsWorld>()
            .map_or_else(PhysicsState::default, PhysicsWorld::save_state);
        let frame = frame_of(world);
        let entities = state.len();
        world
            .resource_mut::<SavedStates>()
            .ok_or_else(|| {
                CommandError::new(
                    codes::INTERNAL,
                    "SavedStates가 없습니다 (PhysicsPlugin 필요)",
                )
            })?
            .0
            .insert(name.clone(), (state, physics, frame));
        Ok(json!({ "name": name, "frame": frame, "entities": entities }))
    }
}

/// `physics.snapshot`으로 저장한 상태로 되돌린다. 저장 뒤에 생긴 엔티티는 지운다.
#[derive(Reflect, Default)]
pub struct PhysicsRestore {
    /// 저장 이름 (기본 "default")
    name: Option<String>,
}

impl Command for PhysicsRestore {
    const NAME: &'static str = "physics.restore";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let name = self.name.unwrap_or_else(|| "default".to_owned());
        let world = &mut *ctx.world;
        let Some((state, physics, frame)) = world
            .resource::<SavedStates>()
            .and_then(|s| s.0.get(&name))
            .cloned()
        else {
            return Err(CommandError::new(
                codes::SNAPSHOT_NOT_FOUND,
                format!("저장된 상태 `{name}`이 없습니다"),
            )
            .hint("먼저 physics.snapshot {\"name\": ...}"));
        };
        let Some(registry) = world.remove_resource::<TypeRegistry>() else {
            return Err(CommandError::new(
                codes::INTERNAL,
                "TypeRegistry가 없습니다",
            ));
        };
        let report = restore_state(world, &registry, &state);
        world.insert_resource(registry);
        if let Some(world_physics) = world.resource_mut::<PhysicsWorld>() {
            world_physics.restore_state(&physics);
        }
        Ok(json!({
            "name": name, "saved_frame": frame, "restored": report.restored,
            "despawned": report.despawned, "lost": report.lost,
        }))
    }
}

/// 관절 목록: 엔티티·상대·종류·지난 틱 오차(거리 관절은 길이 차, 핀은 이음매 거리). `entity`를 주면 그 관절만.
#[derive(Reflect, Default)]
pub struct PhysicsJoints {
    /// 이름, 씬 키, 또는 ID
    entity: Option<String>,
}

impl Command for PhysicsJoints {
    const NAME: &'static str = "physics.joints";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let only = match &self.entity {
            Some(text) => Some(ctx.resolve_entity(text)?),
            None => None,
        };
        let world = &mut *ctx.world;
        let found: Vec<(engine_ecs::Entity, crate::Joint2d)> = world
            .query::<(engine_ecs::Entity, &crate::Joint2d)>()
            .filter(|(e, _)| only.is_none_or(|o| o == *e))
            .map(|(e, j)| (e, j.clone()))
            .collect();
        let joints: Vec<Json> = found
            .iter()
            .map(|(e, j)| {
                let name = world
                    .get::<engine_ecs::Name>(*e)
                    .map_or_else(|| e.to_string(), |n| n.as_str().to_owned());
                json!({
                    "entity": name,
                    "other": if j.other.is_empty() { Json::Null } else { json!(j.other) },
                    "kind": format!("{:?}", j.kind),
                    "rest": j.cache.rest,
                    "error": j.cache.error,
                })
            })
            .collect();
        Ok(json!({ "joints": joints }))
    }
}
