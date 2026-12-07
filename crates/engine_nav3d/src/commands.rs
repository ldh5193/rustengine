//! `nav3d.*` 명령: 굽기, 길 찾기, 에이전트 보내기·상태, 디버그 선.

use engine_command::{Access, Command, CommandContext, CommandError, Json, codes, json};
use engine_ecs::Entity;
use engine_reflect::Reflect;
use glam::{DVec3, Vec3};

use crate::{NavAgent3d, NavDebug3d, NavMesh3d};

fn round(p: DVec3) -> [f64; 3] {
    [
        (p.x * 1000.0).round() / 1000.0,
        (p.y * 1000.0).round() / 1000.0,
        (p.z * 1000.0).round() / 1000.0,
    ]
}

/// 내비메시를 다시 굽는다 (`entity`를 빼면 전부). 정적 콜라이더를 옮긴 뒤에 쓴다.
#[derive(Reflect, Default)]
pub struct Nav3dBake {
    /// 내비메시 엔티티
    entity: Option<String>,
}

impl Command for Nav3dBake {
    const NAME: &'static str = "nav3d.bake";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let targets: Vec<Entity> = match &self.entity {
            Some(name) => vec![ctx.resolve_entity(name)?],
            None => ctx
                .world
                .query::<(Entity, &NavMesh3d)>()
                .map(|(e, _)| e)
                .collect(),
        };
        let mut out = Vec::new();
        for entity in targets {
            let walkable = crate::bake_now(ctx.world, entity).ok_or_else(|| {
                CommandError::new(codes::INVALID_VALUE, "NavMesh3d·PhysicsWorld3d가 없습니다")
            })?;
            let nav = ctx.world.get::<NavMesh3d>(entity);
            out.push(json!({
                "entity": entity.to_string(),
                "walkable": walkable,
                "spans": nav.map(|n| n.data.spans.len()),
                "cells": nav.map(|n| [n.data.nx, n.data.nz]),
                "ms": nav.map(|n| (n.data.bake_ms * 10.0).round() / 10.0),
                "revision": nav.map(|n| n.data.revision),
            }));
        }
        Ok(json!({ "navmeshes": out }))
    }
}

/// 두 월드 점 사이 길: 꺾이는 점·길이·열어 본 칸.
#[derive(Reflect, Default)]
pub struct Nav3dPath {
    /// 출발 [x, y, z]
    from: Vec<f64>,
    /// 목표 [x, y, z]
    to: Vec<f64>,
}

fn point(v: &[f64], name: &str) -> Result<DVec3, CommandError> {
    match v {
        [x, y, z] => Ok(DVec3::new(*x, *y, *z)),
        _ => Err(CommandError::new(
            codes::INVALID_ARGS,
            format!("{name}는 [x, y, z]"),
        )),
    }
}

impl Command for Nav3dPath {
    const NAME: &'static str = "nav3d.path";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let from = point(&self.from, "from")?;
        let to = point(&self.to, "to")?;
        let path = crate::find_path(ctx.world, from, to);
        Ok(match path {
            Some(p) => json!({
                "found": true,
                "points": p.points.iter().map(|q| round(*q)).collect::<Vec<_>>(),
                "length": (p.length * 1000.0).round() / 1000.0,
                "visited": p.visited,
            }),
            None => json!({ "found": false }),
        })
    }
}

/// 에이전트를 목표로 보낸다 (`clear: true`면 멈춤).
#[derive(Reflect, Default)]
pub struct Nav3dMove {
    /// 에이전트 엔티티
    entity: String,
    /// 목표 [x, y, z]
    to: Option<Vec<f64>>,
    /// 목표 지우기
    clear: Option<bool>,
}

impl Command for Nav3dMove {
    const NAME: &'static str = "nav3d.move";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let entity = ctx.resolve_entity(&self.entity)?;
        let target = match (&self.to, self.clear.unwrap_or(false)) {
            (_, true) | (None, _) => None,
            (Some(v), false) => Some(point(v, "to")?),
        };
        #[expect(clippy::cast_possible_truncation, reason = "목표는 f32")]
        let target = target.map(|p| Vec3::new(p.x as f32, p.y as f32, p.z as f32));
        let agent = ctx
            .world
            .get_mut::<NavAgent3d>(entity)
            .ok_or_else(|| CommandError::new(codes::INVALID_VALUE, "NavAgent3d가 없습니다"))?;
        agent.target = target;
        Ok(json!({ "entity": entity.to_string(), "target": target.map(|t| [t.x, t.y, t.z]) }))
    }
}

/// 에이전트 상태: 목표·상태(idle·moving·arrived·blocked)·남은 점·위치.
#[derive(Reflect, Default)]
pub struct Nav3dStatus {
    /// 에이전트 엔티티
    entity: String,
}

impl Command for Nav3dStatus {
    const NAME: &'static str = "nav3d.status";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let entity = ctx.resolve_entity(&self.entity)?;
        let agent = ctx
            .world
            .get::<NavAgent3d>(entity)
            .cloned()
            .ok_or_else(|| CommandError::new(codes::INVALID_VALUE, "NavAgent3d가 없습니다"))?;
        let pos = ctx
            .world
            .get::<engine_transform::GlobalTransform>(entity)
            .map_or(DVec3::ZERO, |g| g.translation);
        Ok(json!({
            "entity": entity.to_string(),
            "status": format!("{:?}", agent.status).to_lowercase(),
            "target": agent.target.map(|t| [t.x, t.y, t.z]),
            "position": round(pos),
            "path": agent.path.iter().map(|q| round(*q)).collect::<Vec<_>>(),
        }))
    }
}

/// 내비메시 디버그 선 (파랑 = 걸을 수 있는 칸 연결, 초록 = 에이전트 길) → `render.screenshot`.
#[derive(Reflect, Default)]
pub struct Nav3dDebug {
    /// 켜기
    on: bool,
}

impl Command for Nav3dDebug {
    const NAME: &'static str = "nav3d.debug";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        ctx.world.insert_resource(NavDebug3d { on: self.on });
        Ok(json!({ "on": self.on }))
    }
}
