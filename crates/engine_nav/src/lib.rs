//! 길찾기: 타일맵 충돌 층을 격자로 보고 A*로 길을 찾는다. `NavAgent`는 그 길을 따라 걷는다.

#[cfg(feature = "ai")]
mod bt;
mod commands;
mod grid;
#[cfg(feature = "script")]
mod script;

use std::collections::BTreeMap;

use engine_app::{App, Plugin, Stage};
use engine_command::CommandAppExt;
use engine_ecs::{Component, Entity, World};
use engine_graphics::{Color, DebugDraw};
use engine_reflect::Reflect;
use engine_scene::SceneAppExt;
use engine_tilemap::Tilemap;
use engine_time::Time;
use engine_transform::{GlobalTransform, Transform};
use glam::DVec2;

pub use commands::{NavDebug, NavPathCommand, NavStatus};
pub use grid::{NavGrid, NavPath};

/// 타일맵마다 격자 (타일이 바뀌면 다시 만든다).
#[derive(Debug, Default)]
pub struct NavGrids {
    grids: BTreeMap<Entity, (u64, NavGrid)>,
    /// 격자·길 그리기
    pub debug: bool,
}

impl NavGrids {
    /// `from`이 들어 있는 첫 격자에서 길을 찾는다.
    #[must_use]
    pub fn find_path(&self, from: DVec2, to: DVec2) -> Option<NavPath> {
        self.grids
            .values()
            .find(|(_, g)| g.cell_at(from).is_some())
            .and_then(|(_, g)| g.find_path(from, to))
    }

    /// 지금 격자들.
    pub fn grids(&self) -> impl Iterator<Item = (Entity, &NavGrid)> {
        self.grids.iter().map(|(e, (_, g))| (*e, g))
    }

    /// 격자 판의 개정 번호 합 (바뀌면 길을 다시 찾는다).
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.grids.values().fold(0, |a, (r, _)| a.wrapping_add(*r))
    }
}

/// 목표까지 길을 따라 걷는 엔티티 (`Transform`을 직접 옮긴다).
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct NavAgent {
    /// 목표 (월드). 없으면 멈춘다
    pub target: Option<DVec2>,
    /// 초당 거리
    pub speed: f64,
    /// 이만큼 가까우면 도착
    pub arrive: f64,
    /// 실행 중 상태 (저장하지 않음, `..Default::default()`로 채운다)
    #[reflect(skip)]
    pub cache: AgentCache,
}

impl Default for NavAgent {
    fn default() -> Self {
        Self {
            target: None,
            speed: 60.0,
            arrive: 2.0,
            cache: AgentCache::default(),
        }
    }
}

impl NavAgent {
    /// 지금 상태: `idle`·`moving`·`arrived`·`blocked`.
    #[must_use]
    pub fn status(&self) -> &'static str {
        self.cache.status
    }

    /// 남은 거쳐 갈 점.
    #[must_use]
    pub fn path(&self) -> &[DVec2] {
        &self.cache.points
    }
}

/// `NavAgent`의 실행 중 상태.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentCache {
    points: Vec<DVec2>,
    planned_for: Option<DVec2>,
    revision: u64,
    status: &'static str,
}

impl Default for AgentCache {
    fn default() -> Self {
        Self {
            points: Vec::new(),
            planned_for: None,
            revision: 0,
            status: "idle",
        }
    }
}

/// 길찾기 기능: 격자 갱신, `NavAgent` 이동, `nav.*` 명령.
#[derive(Debug, Clone, Copy, Default)]
pub struct NavPlugin;

impl Plugin for NavPlugin {
    fn build(&self, app: &mut App) {
        app.register_component::<NavAgent>()
            .insert_resource(NavGrids::default())
            .register_command::<NavPathCommand>()
            .register_command::<NavStatus>()
            .register_command::<NavDebug>()
            .add_systems(Stage::Update, update_grids)
            .add_systems(Stage::Update, move_agents)
            .add_systems(Stage::PostUpdate, draw_debug);
        #[cfg(feature = "ai")]
        bt::install(app);
        #[cfg(feature = "script")]
        script::install(app);
    }
}

fn update_grids(world: &mut World) {
    let maps: Vec<(Entity, u64, GlobalTransform)> = world
        .query::<(Entity, &Tilemap, &GlobalTransform)>()
        .map(|(e, m, g)| (e, m.revision(), *g))
        .collect();
    let Some(mut grids) = world.remove_resource::<NavGrids>() else {
        return;
    };
    grids.grids.retain(|e, _| maps.iter().any(|(m, ..)| m == e));
    for (entity, revision, global) in maps {
        if revision == 0
            || grids
                .grids
                .get(&entity)
                .is_some_and(|(r, _)| *r == revision)
        {
            continue;
        }
        let Some(map) = world.get::<Tilemap>(entity) else {
            continue;
        };
        engine_diag::profile_scope!("nav_grid");
        let (width, height) = map.size();
        let blocked = (0..height)
            .flat_map(|y| (0..width).map(move |x| (x, y)))
            .map(|(x, y)| map.solid(x, y))
            .collect();
        let scale = DVec2::new(f64::from(global.scale.x), f64::from(global.scale.y));
        let cell = DVec2::new(f64::from(map.tile_size.x), f64::from(map.tile_size.y)) * scale;
        grids.grids.insert(
            entity,
            (
                revision,
                NavGrid {
                    width,
                    height,
                    origin: global.translation.truncate(),
                    cell,
                    blocked,
                },
            ),
        );
    }
    world.insert_resource(grids);
}

fn move_agents(world: &mut World) {
    let dt = world
        .resource::<Time>()
        .map_or(0.0, |t| f64::from(t.delta_secs()));
    let Some(grids) = world.remove_resource::<NavGrids>() else {
        return;
    };
    let revision = grids.revision();
    for (_, agent, transform) in world.query::<(Entity, &mut NavAgent, &mut Transform)>() {
        let Some(target) = agent.target else {
            agent.cache.status = "idle";
            agent.cache.points.clear();
            continue;
        };
        let here = transform.translation.truncate();
        let stale = agent.cache.planned_for != Some(target) || agent.cache.revision != revision;
        if stale {
            agent.cache.planned_for = Some(target);
            agent.cache.revision = revision;
            if let Some(path) = grids.find_path(here, target) {
                agent.cache.points = path.points;
                agent.cache.status = "moving";
            } else {
                agent.cache.points.clear();
                agent.cache.status = "blocked";
            }
        }
        if agent.cache.status != "moving" {
            continue;
        }
        let mut budget = agent.speed * dt;
        let mut at = here;
        while let Some(&next) = agent.cache.points.first() {
            let d = at.distance(next);
            if d <= budget {
                at = next;
                budget -= d;
                agent.cache.points.remove(0);
            } else {
                at += (next - at) / d * budget;
                break;
            }
        }
        if agent.cache.points.is_empty() || at.distance(target) <= agent.arrive {
            agent.cache.points.clear();
            agent.cache.status = "arrived";
        }
        transform.translation.x = at.x;
        transform.translation.y = at.y;
    }
    world.insert_resource(grids);
}

fn draw_debug(world: &mut World) {
    let Some(grids) = world.resource::<NavGrids>() else {
        return;
    };
    if !grids.debug {
        return;
    }
    let mut lines = Vec::new();
    for (_, grid) in grids.grids() {
        for y in 0..grid.height {
            for x in 0..grid.width {
                if grid.blocked[y * grid.width + x] {
                    let c = grid.center(x, y);
                    let h = grid.cell * 0.4;
                    let corners = [
                        c + DVec2::new(-h.x, -h.y),
                        c + DVec2::new(h.x, -h.y),
                        c + DVec2::new(h.x, h.y),
                        c + DVec2::new(-h.x, h.y),
                    ];
                    for i in 0..4 {
                        lines.push((
                            corners[i],
                            corners[(i + 1) % 4],
                            Color::rgba(1.0, 0.3, 0.3, 0.8),
                        ));
                    }
                }
            }
        }
    }
    let paths: Vec<(DVec2, Vec<DVec2>)> = world
        .query::<(&NavAgent, &Transform)>()
        .map(|(a, t)| (t.translation.truncate(), a.path().to_vec()))
        .collect();
    for (start, points) in paths {
        let mut at = start;
        for p in points {
            lines.push((at, p, Color::rgba(0.3, 1.0, 0.4, 1.0)));
            at = p;
        }
    }
    if let Some(draw) = world.resource_mut::<DebugDraw>() {
        for (a, b, color) in lines {
            draw.line(a, b, color);
        }
    }
}

#[cfg(test)]
mod tests;
