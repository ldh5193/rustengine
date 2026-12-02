//! `nav.*` 명령.

use engine_command::{Access, Command, CommandContext, CommandError, codes};
use engine_ecs::{Entity, Name};
use engine_reflect::Reflect;
use glam::DVec2;
use serde_json::{Value as Json, json};

use crate::{NavAgent, NavGrids};

fn grids<'a>(ctx: &'a mut CommandContext<'_>) -> Result<&'a mut NavGrids, CommandError> {
    ctx.world
        .resource_mut::<NavGrids>()
        .ok_or_else(|| CommandError::new(codes::INTERNAL, "NavGrids가 없습니다 (NavPlugin)"))
}

/// 두 월드 점 사이 길: 거쳐 갈 점·길이·열어 본 칸. 못 가면 `found: false`.
#[derive(Reflect, Default)]
pub struct NavPathCommand {
    /// 출발 x
    pub x0: f64,
    /// 출발 y
    pub y0: f64,
    /// 목표 x
    pub x1: f64,
    /// 목표 y
    pub y1: f64,
}

impl Command for NavPathCommand {
    const NAME: &'static str = "nav.path";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let (from, to) = (DVec2::new(self.x0, self.y0), DVec2::new(self.x1, self.y1));
        Ok(match grids(ctx)?.find_path(from, to) {
            Some(path) => json!({
                "found": true,
                "points": path.points.iter().map(|p| [p.x, p.y]).collect::<Vec<_>>(),
                "length": path.length,
                "explored": path.explored,
            }),
            None => json!({ "found": false }),
        })
    }
}

/// `NavAgent` 상태: 목표·상태(idle·moving·arrived·blocked)·남은 점. 엔티티를 빼면 전체.
#[derive(Reflect, Default)]
pub struct NavStatus {
    /// 이름, 씬 키, 또는 ID
    pub entity: Option<String>,
}

impl Command for NavStatus {
    const NAME: &'static str = "nav.status";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let only = match &self.entity {
            Some(text) => Some(ctx.resolve_entity(text)?),
            None => None,
        };
        let mut rows: Vec<(Entity, Json)> = ctx
            .world
            .query::<(Entity, &NavAgent)>()
            .filter(|(e, _)| only.is_none_or(|o| o == *e))
            .map(|(e, a)| {
                (
                    e,
                    json!({
                        "entity": e.to_string(),
                        "target": a.target.map(|t| [t.x, t.y]),
                        "status": a.status(),
                        "points": a.path().iter().map(|p| [p.x, p.y]).collect::<Vec<_>>(),
                    }),
                )
            })
            .collect();
        rows.sort_by_key(|(e, _)| e.to_bits());
        for (e, row) in &mut rows {
            row["name"] = json!(ctx.world.get::<Name>(*e).map(|n| n.0.clone()));
        }
        Ok(json!({ "agents": rows.into_iter().map(|(_, r)| r).collect::<Vec<_>>() }))
    }
}

/// 격자(막힌 칸 빨강)와 에이전트 길(초록)을 디버그 선으로 그린다 → `render.screenshot`.
#[derive(Reflect, Default)]
pub struct NavDebug {
    /// 켜기
    pub on: bool,
}

impl Command for NavDebug {
    const NAME: &'static str = "nav.debug";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        grids(ctx)?.debug = self.on;
        Ok(json!({ "debug": self.on }))
    }
}
