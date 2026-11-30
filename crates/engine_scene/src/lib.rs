//! 씬: 월드를 텍스트(RON) 파일로 저장하고 다시 불러온다 (설계 §4.7).
//!
//! UE 대응: `.umap` 저장·로드. 차이점: 결과물이 사람이 읽고 git으로 비교할 수 있는 텍스트이고,
//! 엔진을 켜지 않고도 스키마(`.engine/schema.json`)로 검증할 수 있다.
//!
//! ```ignore
//! app.add_plugins(ScenePlugin)
//!    .register_component::<Health>();          // 씬에 저장할 컴포넌트 등록
//!
//! let text = save_scene(world)?;               // 월드 → RON 텍스트
//! load_scene(world, &text)?;                   // RON 텍스트 → 월드
//! ```

mod defaults;
pub mod diff;
mod doc;
pub mod prefab;
mod registry;
mod rollback;
pub mod schema;
mod world_io;

use std::path::{Path, PathBuf};

use engine_app::{App, AppArgs, Plugin};
use engine_ecs::{Component, World};
use engine_reflect::Reflect;

pub use defaults::{fill_defaults, strip_defaults};
pub use doc::{FORMAT, SceneDoc, SceneEntityDoc, SceneError};
pub use prefab::{PrefabInstance, PrefabLoader, PrefabPart, PrefabRef};
pub use registry::{ComponentRegistration, TypeRegistry};
pub use rollback::{RestoreReport, WorldState, capture_state, restore_state};
pub use schema::Schema;
pub use world_io::{
    LoadReport, PrefabRefresh, SceneKey, Transient, clear_scene_entities, refresh_prefab_instances,
    snapshot, spawn_expanded, spawn_scene,
};

/// 씬 기능: [`TypeRegistry`] 리소스를 넣고, `--export-schema <경로>`가 있으면 시작 시 스키마를 쓴다.
#[derive(Debug, Clone, Copy, Default)]
pub struct ScenePlugin;

impl Plugin for ScenePlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(TypeRegistry::new());
        let export = app
            .world()
            .resource::<AppArgs>()
            .and_then(|a| a.export_schema.clone());
        if let Some(path) = export {
            // 시작 시스템으로 실행: 게임이 build 단계에서 등록한 컴포넌트가 모두 들어간 뒤라야 한다.
            app.add_startup_system(move |world: &mut World| write_schema(world, &path));
        }
    }
}

fn write_schema(world: &World, path: &Path) {
    let Some(registry) = world.resource::<TypeRegistry>() else {
        return;
    };
    let schema = schema::export(registry);
    let written = serde_json::to_vec_pretty(&schema)
        .map_err(std::io::Error::other)
        .and_then(|bytes| engine_platform::fs::write_output_file(path, &bytes));
    match written {
        Ok(()) => tracing::info!(
            path = %path.display(),
            components = schema.components.len(),
            types = schema.types.len(),
            "스키마를 내보냈습니다"
        ),
        Err(error) => tracing::error!(path = %path.display(), %error, "스키마 내보내기 실패"),
    }
}

/// App에 씬 관련 등록 함수를 더한다.
pub trait SceneAppExt {
    /// 컴포넌트를 씬 저장·로드 대상으로 등록한다. `Default`가 기본값 생략·채우기의 기준이 된다.
    fn register_component<T: Component + Reflect + Default>(&mut self) -> &mut Self;
}

impl SceneAppExt for App {
    fn register_component<T: Component + Reflect + Default>(&mut self) -> &mut Self {
        let registry = self.world_mut().resource_mut::<TypeRegistry>();
        if engine_diag::engine_ensure!(
            registry.is_some(),
            "register_component 전에 ScenePlugin(또는 DefaultPlugins)을 추가해야 합니다"
        ) && let Some(registry) = registry
        {
            registry.register::<T>();
        }
        self
    }
}

fn missing_registry() -> SceneError {
    SceneError::Shape {
        path: "(월드)".to_owned(),
        message: "TypeRegistry 리소스가 없습니다 (ScenePlugin 필요)".to_owned(),
    }
}

/// 이 리소스가 있으면 씬 저장을 막는다 (이유). 라이브 코딩에서 핫패치가 컴포넌트 모양을 바꿨는데
/// 아직 재시작하지 않은 상태(dirty-schema)처럼, 저장하면 에셋이 망가질 수 있을 때 넣는다.
/// UE Hot Reload가 블루프린트를 망가뜨리던 문제를 막는 장치 (설계 §4.8).
#[derive(Debug, Clone)]
pub struct SaveBlock(pub String);

/// 월드를 씬 텍스트로 저장한다.
///
/// # Errors
/// `TypeRegistry` 리소스가 없거나 [`SaveBlock`]이 있으면 에러.
pub fn save_scene(world: &World) -> Result<String, SceneError> {
    if let Some(block) = world.resource::<SaveBlock>() {
        return Err(SceneError::Shape {
            path: "(월드)".to_owned(),
            message: format!("씬 저장이 막혀 있습니다: {}", block.0),
        });
    }
    let registry = world
        .resource::<TypeRegistry>()
        .ok_or_else(missing_registry)?;
    Ok(snapshot(world, registry).to_ron())
}

/// 씬 텍스트를 읽어 월드에 엔티티를 만든다. 프리팹 인스턴스는 [`PrefabLoader`]로 펼친다.
///
/// # Errors
/// 문법·구조·타입 오류, 프리팹을 찾을 수 없음. 실패하면 월드는 호출 전 상태 그대로다.
pub fn load_scene(world: &mut World, text: &str) -> Result<LoadReport, SceneError> {
    let doc = SceneDoc::parse(text)?;
    let expanded = prefab::expand_in_world(world, &doc)?;
    let registry = world
        .remove_resource::<TypeRegistry>()
        .ok_or_else(missing_registry)?;
    let result = spawn_expanded(world, &registry, &expanded);
    world.insert_resource(registry);
    result
}

/// 씬을 파일로 저장한다.
///
/// # Errors
/// 레지스트리가 없거나 파일을 쓸 수 없으면 에러 메시지.
pub fn save_scene_file(world: &World, path: &Path) -> Result<(), String> {
    let text = save_scene(world).map_err(|e| e.to_string())?;
    engine_platform::fs::write_output_file(path, text.as_bytes()).map_err(|e| e.to_string())
}

/// 씬 파일을 읽어 월드에 엔티티를 만든다. (M4에서 에셋 시스템 경유로 바뀐다.)
///
/// # Errors
/// 파일을 읽을 수 없거나 씬이 잘못됐으면 에러 메시지.
pub fn load_scene_file(world: &mut World, path: &Path) -> Result<LoadReport, String> {
    let text =
        engine_platform::fs::read_text(path).map_err(|e| format!("{}: {e}", path.display()))?;
    load_scene(world, &text).map_err(|e| format!("{}: {e}", path.display()))
}

/// 스키마 파일의 기본 위치.
#[must_use]
pub fn default_schema_path() -> PathBuf {
    PathBuf::from(".engine/schema.json")
}

#[cfg(test)]
mod prefab_tests;
#[cfg(test)]
mod tests;
