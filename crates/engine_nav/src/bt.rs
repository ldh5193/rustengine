//! 비헤이비어 트리 태스크 `MoveToPath`: 블랙보드 위치까지 벽을 돌아 걸어간다.

use engine_ai::{BtAction, BtAppExt, BtContext, Status};
use engine_app::App;
use engine_graph::KeyVec2;
use engine_reflect::Reflect;
use glam::DVec2;

use crate::NavGrids;

/// 블랙보드의 위치까지 길을 찾아 걸어간다. 도착하면 성공, 길이 없거나 키가 없으면 실패.
#[derive(Debug, Clone, Reflect)]
pub struct MoveToPath {
    /// 목표 위치 키
    pub target: KeyVec2,
    /// 초당 거리
    pub speed: f64,
    /// 이만큼 가까우면 도착
    pub accept_radius: f64,
    #[reflect(skip)]
    points: Vec<DVec2>,
    #[reflect(skip)]
    planned: Option<(DVec2, u64)>,
}

impl Default for MoveToPath {
    fn default() -> Self {
        Self {
            target: KeyVec2::default(),
            speed: 60.0,
            accept_radius: 4.0,
            points: Vec::new(),
            planned: None,
        }
    }
}

impl BtAction for MoveToPath {
    fn tick(&mut self, ctx: &mut BtContext<'_>) -> Status {
        let (Some(goal), Some(here)) = (ctx.blackboard.vec2(&self.target), ctx.position()) else {
            return Status::Failure;
        };
        if here.distance(goal) <= self.accept_radius {
            return Status::Success;
        }
        let Some(grids) = ctx.world.resource::<NavGrids>() else {
            return Status::Failure;
        };
        let revision = grids.revision();
        if self.planned != Some((goal, revision)) {
            let Some(path) = grids.find_path(here, goal) else {
                return Status::Failure;
            };
            self.points = path.points;
            self.planned = Some((goal, revision));
        }
        let Some(&next) = self.points.first() else {
            return Status::Success;
        };
        if ctx.step_towards(next, self.speed, 1.0) {
            self.points.remove(0);
        }
        Status::Running
    }

    fn abort(&mut self, _ctx: &mut BtContext<'_>) {
        self.points.clear();
        self.planned = None;
    }
}

pub(crate) fn install(app: &mut App) {
    app.register_bt_action::<MoveToPath>();
}
