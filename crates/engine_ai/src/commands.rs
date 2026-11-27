//! `bt.*` 명령: 비헤이비어 트리 조사 (UE BT 디버거를 텍스트로).

use engine_asset::AssetServer;
use engine_command::{Access, Command, CommandContext, CommandError, Json, json};
use engine_ecs::{Entity, Name, World};
use engine_reflect::Reflect;

use crate::{BehaviorTree, Blackboard, BtRunner, BtTrees};

fn name_of(world: &World, entity: Entity) -> Json {
    world
        .get::<Name>(entity)
        .map_or(Json::Null, |n| Json::from(n.as_str()))
}

/// 비헤이비어 트리 상태: 실행 중인 경로(루트 → 잎), 노드별 마지막 결과, 블랙보드, 최근 전이, 컴파일 오류.
/// 엔티티를 주지 않으면 트리가 붙은 엔티티 목록과 각자의 실행 중 잎.
#[derive(Reflect, Default)]
pub struct BtStatus {
    /// 이름, 씬 키, 또는 ID
    entity: Option<String>,
    /// 최근 전이를 몇 개까지 (기본 10)
    history: Option<u32>,
}

impl Command for BtStatus {
    const NAME: &'static str = "bt.status";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let Some(text) = self.entity else {
            let mut list: Vec<(Entity, String)> = ctx
                .world
                .query::<(Entity, &BehaviorTree)>()
                .map(|(e, b)| (e, b.asset.path.clone()))
                .collect();
            list.sort_by_key(|(e, _)| e.to_bits());
            let rows: Vec<Json> = list
                .iter()
                .map(|(e, path)| {
                    let leaf = ctx.world.get::<BtRunner>(*e).and_then(|r| r.active_leaf().map(str::to_owned));
                    json!({ "entity": e.to_string(), "name": name_of(ctx.world, *e), "tree": path, "leaf": leaf })
                })
                .collect();
            return Ok(json!({ "trees": rows }));
        };
        let entity = ctx.resolve_entity(&text)?;
        let world = &mut *ctx.world;
        let asset = world
            .get::<BehaviorTree>(entity)
            .map(|b| b.asset.clone())
            .ok_or_else(|| {
                CommandError::new(
                    engine_command::codes::COMPONENT_MISSING,
                    format!("{text}에 BehaviorTree가 없습니다"),
                )
                .hint("bt.status를 인자 없이 실행하면 트리가 붙은 엔티티 목록이 나옵니다")
            })?;
        let error = world
            .resource_mut::<AssetServer>()
            .and_then(|s| s.resolve(&asset))
            .and_then(|id| {
                world
                    .resource::<BtTrees>()
                    .and_then(|t| t.error(id))
                    .map(str::to_owned)
            });
        let blackboard = world
            .get::<Blackboard>(entity)
            .map_or(Json::Null, Blackboard::to_json);
        let Some(runner) = world.get::<BtRunner>(entity) else {
            return Ok(json!({
                "entity": entity.to_string(), "name": name_of(world, entity), "tree": asset.path,
                "error": error, "started": false, "blackboard": blackboard,
            }));
        };
        let nodes: serde_json::Map<String, Json> =
            runner.tree().map_or_else(serde_json::Map::new, |tree| {
                tree.ids
                    .iter()
                    .zip(&runner.last)
                    .filter_map(|(id, last)| last.map(|r| (id.clone(), Json::from(r.as_str()))))
                    .collect()
            });
        let keep = self.history.unwrap_or(10) as usize;
        let history: Vec<Json> = runner
            .history()
            .collect::<Vec<_>>()
            .iter()
            .rev()
            .take(keep)
            .rev()
            .map(|t| json!({ "tick": t.tick, "from": t.from, "to": t.to }))
            .collect();
        Ok(json!({
            "entity": entity.to_string(),
            "name": name_of(world, entity),
            "tree": asset.path,
            "error": error,
            "started": true,
            "ticks": runner.ticks(),
            "active": runner.active_path(),
            "leaf": runner.active_leaf(),
            "nodes": nodes,
            "blackboard": blackboard,
            "history": history,
        }))
    }
}
