//! AI: 비헤이비어 트리 (M10, 첫 도메인 그래프). UE 대응: `AIModule`의 `BehaviorTree` + `Blackboard`.
//!
//! ```text
//! assets/ai/guard.bt.ron ──(engine_graph: parse·check)──► compile ──► Arc<CompiledTree>  (에셋당 하나)
//!                                                                       │
//!  엔티티: BehaviorTree { asset } + Blackboard + BtRunner(자동) ──FixedUpdate──► 액션.tick(ctx)
//! ```
//!
//! ```ignore
//! app.add_plugins(AiPlugin)                    // DefaultPlugins에 들어 있음 (ai 기능)
//!    .register_bt_action::<LookAround>();      // 게임 태스크: Reflect + Clone + Default + BtAction
//! commands.spawn((Transform::default(), BehaviorTree::new("ai/guard.bt.ron")));
//! ```
//!
//! - 그래프 파일을 저장하면 다시 컴파일해 그 트리를 쓰는 엔티티가 처음부터 다시 돈다 (블랙보드는 유지).
//!   컴파일 오류면 이전 트리를 계속 쓰고 오류를 로그와 `bt.status`에 남긴다.
//! - 조사: `bt.status {entity}` — 실행 경로, 노드별 마지막 결과, 블랙보드, 최근 전이 (UE BT 디버거).

mod blackboard;
mod commands;
mod nodes;
mod runner;
mod tree;

use std::collections::HashMap;
use std::sync::Arc;

use engine_app::{App, Plugin, Stage};
use engine_asset::{AssetId, AssetRef, AssetServer};
use engine_command::CommandAppExt;
use engine_ecs::{Component, Entity, World};
use engine_graph::{GraphAppExt, GraphCatalog, GraphDoc};
use engine_reflect::Reflect;
use engine_scene::SceneAppExt;

pub use blackboard::{BbValue, Blackboard};
pub use commands::BtStatus;
pub use nodes::{
    Abort, BtAction, BtContext, ClearKey, Compare, Cooldown, DOMAIN, EXTENSION, Follow, IfBool,
    IfCompare, IfSet, MoveTo, Root, Selector, Sequence, SetBool, Status, Wait, domain, task_spec,
};
pub use runner::{BtRunner, NodeResult, Transition};
pub use tree::{BtActions, CompiledTree, build, compile};

/// 엔티티에 비헤이비어 트리를 붙인다 (UE `RunBehaviorTree`). 씬에 저장된다.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Eq, Default)]
pub struct BehaviorTree {
    /// 트리 에셋 (`ai/guard.bt.ron`)
    pub asset: AssetRef,
}

impl BehaviorTree {
    /// 경로로 만든다.
    #[must_use]
    pub fn new(path: &str) -> Self {
        Self {
            asset: AssetRef::path(path),
        }
    }
}

/// 에셋별 컴파일 결과.
#[derive(Default)]
struct CacheEntry {
    tree: Option<Arc<CompiledTree>>,
    error: Option<String>,
}

/// 컴파일된 트리 캐시 (에셋 → 트리).
#[derive(Default)]
pub struct BtTrees {
    entries: HashMap<AssetId, CacheEntry>,
}

impl BtTrees {
    /// 에셋의 마지막 컴파일 오류.
    #[must_use]
    pub fn error(&self, id: AssetId) -> Option<&str> {
        self.entries.get(&id).and_then(|e| e.error.as_deref())
    }
}

/// 비헤이비어 트리 기능.
#[derive(Debug, Clone, Copy, Default)]
pub struct AiPlugin;

impl Plugin for AiPlugin {
    fn build(&self, app: &mut App) {
        if !app.world().contains_resource::<GraphCatalog>() {
            app.add_plugins(engine_graph::GraphPlugin);
        }
        app.add_graph_domain(domain())
            .insert_resource(BtActions::default())
            .insert_resource(BtTrees::default())
            .register_component::<BehaviorTree>()
            .register_bt_action::<Wait>()
            .register_bt_action::<ClearKey>()
            .register_bt_action::<SetBool>()
            .register_bt_action::<MoveTo>()
            .register_bt_action::<Follow>()
            .register_command::<BtStatus>()
            .add_systems(Stage::FixedUpdate, run_trees);
    }
}

/// App에 비헤이비어 트리 액션을 더한다.
pub trait BtAppExt {
    /// 태스크 노드 종류를 등록한다: 카탈로그(이름 = 타입 이름, 매개변수 = 필드)와 컴파일러 양쪽.
    fn register_bt_action<T: BtAction + Reflect + Clone + Default>(&mut self) -> &mut Self;
}

impl BtAppExt for App {
    fn register_bt_action<T: BtAction + Reflect + Clone + Default>(&mut self) -> &mut Self {
        let spec = task_spec::<T>();
        let name = spec.name.clone();
        self.add_graph_node(DOMAIN, spec);
        if let Some(actions) = self.world_mut().resource_mut::<BtActions>() {
            actions.factories.insert(name, tree::factory::<T>);
        }
        self
    }
}

/// 에셋의 트리 (필요하면 읽어서 컴파일). 바뀐 에셋은 다시 컴파일.
fn tree_for(world: &mut World, id: AssetId, reload: bool) -> Option<Arc<CompiledTree>> {
    if !reload && let Some(entry) = world.resource::<BtTrees>().and_then(|t| t.entries.get(&id)) {
        return entry.tree.clone();
    }
    let server = world.resource_mut::<AssetServer>()?;
    let path = server
        .entry(id)
        .map_or_else(String::new, |e| e.path.clone());
    let compiled = server
        .read_text(id)
        .and_then(|text| GraphDoc::parse(&text).map_err(|e| e.to_string()))
        .map_err(|e| vec![e])
        .and_then(|doc| {
            let catalog = world.resource::<GraphCatalog>().map(|c| &c.0);
            let actions = world.resource::<BtActions>();
            match (catalog, actions) {
                (Some(catalog), Some(actions)) => compile(&doc, &path, catalog, actions),
                _ => Err(vec!["AiPlugin 리소스가 없습니다".to_owned()]),
            }
        });
    let trees = world.resource_mut::<BtTrees>()?;
    let entry = trees.entries.entry(id).or_default();
    match compiled {
        Ok(tree) => {
            tracing::debug!(path, nodes = tree.len(), "비헤이비어 트리 컴파일");
            entry.tree = Some(Arc::new(tree));
            entry.error = None;
        }
        Err(errors) => {
            let message = errors.join("; ");
            tracing::error!(path, error = %message, "비헤이비어 트리 컴파일 실패 (이전 트리를 계속 씀)");
            entry.error = Some(message);
        }
    }
    entry.tree.clone()
}

/// `FixedUpdate`: 트리가 붙은 엔티티마다 한 틱.
fn run_trees(world: &mut World) {
    let mut targets: Vec<(Entity, AssetRef)> = world
        .query::<(Entity, &BehaviorTree)>()
        .map(|(e, b)| (e, b.asset.clone()))
        .collect();
    let changed = world
        .resource_mut::<AssetServer>()
        .map_or_else(Vec::new, |s| s.take_changed("graph"));
    // 가져간 변경 알림은 엔티티가 없어도 처리한다: 캐시에 있는 트리만 다시 컴파일 (없는 것은 쓸 때 읽음)
    for id in changed {
        let cached = world
            .resource::<BtTrees>()
            .is_some_and(|t| t.entries.contains_key(&id));
        if cached {
            tree_for(world, id, true);
        }
    }
    if targets.is_empty() {
        return;
    }
    engine_diag::profile_scope!("behavior_trees");
    // 실행 순서 고정 (결정성): 엔티티 번호순
    targets.sort_by_key(|(e, _)| e.to_bits());
    let dt = world
        .resource::<engine_time::Time>()
        .map_or(1.0 / 60.0, engine_time::Time::fixed_delta_secs_f64);
    for (entity, asset) in targets {
        let Some(id) = world
            .resource_mut::<AssetServer>()
            .and_then(|s| s.resolve(&asset))
        else {
            continue;
        };
        let Some(tree) = tree_for(world, id, false) else {
            continue;
        };
        if !world.has::<Blackboard>(entity) {
            world.insert(entity, Blackboard::default());
        }
        if !world.has::<BtRunner>(entity) {
            world.insert(entity, BtRunner::default());
        }
        let (Some(mut runner), Some(mut blackboard)) = (
            world.get_mut::<BtRunner>(entity).map(std::mem::take),
            world.get_mut::<Blackboard>(entity).map(std::mem::take),
        ) else {
            continue;
        };
        if !runner.tree.as_ref().is_some_and(|t| Arc::ptr_eq(t, &tree)) {
            runner.set_tree(tree, world, entity, &mut blackboard, dt);
        }
        runner.tick(world, entity, &mut blackboard, dt);
        // 액션이 자기 엔티티를 지웠으면 돌려놓을 곳이 없다
        if let Some(slot) = world.get_mut::<BtRunner>(entity) {
            *slot = runner;
        }
        if let Some(slot) = world.get_mut::<Blackboard>(entity) {
            *slot = blackboard;
        }
    }
}

#[cfg(test)]
mod tests;
