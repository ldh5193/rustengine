//! 실행 중 프리팹 핫 리로드: 저장된 `*.prefab.ron`을 모든 인스턴스에 반영한다 (덮어쓴 값 유지).

use engine_app::{App, Plugin, Stage};
use engine_asset::{AssetId, AssetServer};
use engine_command::{Access, Command, CommandAppExt, CommandContext, CommandError, Json, json};
use engine_ecs::World;
use engine_reflect::Reflect;
use engine_scene::{PrefabRefresh, TypeRegistry, refresh_prefab_instances};

/// 바뀐 프리팹 파일 알림 리소스 (바뀔 때마다 `generation`이 오른다).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PrefabChanges {
    /// 바뀔 때마다 1씩 오른다.
    pub generation: u64,
    /// 마지막에 바뀐 파일 (에셋 폴더 기준 경로).
    pub paths: Vec<String>,
}

#[derive(Debug, Default)]
struct PrefabWatch {
    registered: bool,
}

/// 프리팹 핫 리로드 기능 (`DefaultPlugins`가 넣는다).
#[derive(Debug, Clone, Copy, Default)]
pub struct PrefabReloadPlugin;

impl Plugin for PrefabReloadPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(PrefabWatch::default())
            .insert_resource(PrefabChanges::default())
            .register_command::<PrefabReload>()
            .add_systems(Stage::First, prefab_hot_reload);
    }
}

fn refresh(world: &mut World) -> PrefabRefresh {
    let Some(registry) = world.remove_resource::<TypeRegistry>() else {
        return PrefabRefresh::default();
    };
    let out = refresh_prefab_instances(world, &registry);
    world.insert_resource(registry);
    for error in &out.errors {
        tracing::warn!(%error, "프리팹 다시 펼치기 실패 (그 인스턴스는 그대로)");
    }
    out
}

fn prefab_hot_reload(world: &mut World) {
    let first = world
        .resource_mut::<PrefabWatch>()
        .is_some_and(|w| !std::mem::replace(&mut w.registered, true));
    let Some(server) = world.resource_mut::<AssetServer>() else {
        return;
    };
    if first {
        let ids: Vec<AssetId> = server
            .index()
            .iter()
            .filter(|e| e.importer == "prefab")
            .map(|e| AssetId::from_uid(&e.uid))
            .collect();
        for id in ids {
            server.watch(id);
        }
    }
    let changed = server.take_changed("prefab");
    if changed.is_empty() {
        return;
    }
    let paths: Vec<String> = changed
        .iter()
        .filter_map(|id| server.entry(*id).map(|e| e.path.clone()))
        .collect();
    if let Some(changes) = world.resource_mut::<PrefabChanges>() {
        changes.generation += 1;
        changes.paths.clone_from(&paths);
    }
    let out = refresh(world);
    tracing::info!(
        files = ?paths,
        instances = out.instances,
        changed = out.changed.len(),
        spawned = out.spawned.len(),
        despawned = out.despawned.len(),
        "프리팹 핫 리로드"
    );
}

/// 프리팹 파일을 다시 읽어 모든 인스턴스에 반영한다 (덮어쓴 값·엔티티 ID 유지).
/// 파일 감시가 꺼진 헤드리스에서 쓴다.
#[derive(Reflect, Default)]
pub struct PrefabReload;

impl Command for PrefabReload {
    const NAME: &'static str = "prefab.reload";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let out = refresh(ctx.world);
        Ok(json!({
            "instances": out.instances,
            "changed": out.changed,
            "spawned": out.spawned,
            "despawned": out.despawned,
            "errors": out.errors,
        }))
    }
}
