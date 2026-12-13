//! AI: 비헤이비어 트리(`AiPlugin`, `BehaviorTree`, `Blackboard`, `register_bt_action`).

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
pub use tree::{BtActions, CompiledTree, TreeError, build, compile};

/// 엔티티에 비헤이비어 트리를 붙인다. 씬에 저장된다.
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
    /// 태스크 노드 종류를 카탈로그와 컴파일러에 등록한다.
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
        .map_err(|e| e.to_string())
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

/// `Time`이 없을 때 쓰는 틱 간격 (초).
const FALLBACK_TICK_SECS: f64 = 1.0 / 60.0;

fn run_trees(world: &mut World) {
    let mut targets: Vec<(Entity, AssetRef)> = world
        .query::<(Entity, &BehaviorTree)>()
        .map(|(e, b)| (e, b.asset.clone()))
        .collect();
    let changed = world
        .resource_mut::<AssetServer>()
        .map_or_else(Vec::new, |s| s.take_changed("graph"));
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
    // 결정성을 위해 엔티티 번호순으로 돌린다.
    targets.sort_by_key(|(e, _)| e.to_bits());
    let dt = world
        .resource::<engine_time::Time>()
        .map_or(FALLBACK_TICK_SECS, engine_time::Time::fixed_delta_secs_f64);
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
