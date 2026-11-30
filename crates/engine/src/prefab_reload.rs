//! 실행 중 프리팹 핫 리로드: `*.prefab.ron`을 저장하면 모든 인스턴스가 새 프리팹을 따른다 (덮어쓴 값은 유지).
//!
//! ```text
//! 파일 감시(AssetServer) ─► take_changed("prefab") ─► refresh_prefab_instances ─► 바뀐 컴포넌트만 다시 넣음
//! ```
//! UE의 블루프린트 컴파일 → 레벨의 인스턴스 재구성에 해당한다. 감시는 창 모드와 `--remote`일 때만 켜진다
//! (헤드리스 테스트는 결정적이어야 하므로) — 그 밖에는 `prefab.reload` 명령으로 직접 부른다.

use engine_app::{App, Plugin, Stage};
use engine_asset::{AssetId, AssetServer};
use engine_command::{Access, Command, CommandAppExt, CommandContext, CommandError, Json, json};
use engine_ecs::World;
use engine_reflect::Reflect;
use engine_scene::{PrefabRefresh, TypeRegistry, refresh_prefab_instances};

/// 바뀐 프리팹 파일 알림 리소스: 파일 감시가 프리팹 변경을 볼 때마다 `generation`이 오른다.
/// 프리팹 텍스트를 따로 들고 있는 쪽(에디터)이 다시 읽을 때를 안다.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PrefabChanges {
    /// 바뀔 때마다 1씩 오른다.
    pub generation: u64,
    /// 마지막에 바뀐 파일 (에셋 폴더 기준 경로).
    pub paths: Vec<String>,
}

/// 프리팹 파일 감시를 등록했는지 (처음 한 번).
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

/// 다시 펼치고 결과를 로그로 남긴다.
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

/// 프리팹 파일을 다시 읽어 모든 인스턴스에 반영한다 (덮어쓴 값·실행 중에 바꾼 값은 유지, 엔티티 ID 유지).
/// 파일 감시가 켜져 있으면 저장할 때 저절로 되므로, 감시가 꺼진 헤드리스나 확인용으로 쓴다.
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
