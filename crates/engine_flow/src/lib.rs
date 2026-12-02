//! 게임 흐름: 씬 바꾸기·덧붙이기(`SceneFlow`), 문자열 상태(`GameState`), 저장 슬롯(`Saved`).

mod commands;
#[cfg(feature = "script")]
mod script;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use engine_app::{App, AppArgs, Plugin, Stage};
use engine_asset::AssetServer;
use engine_command::CommandAppExt;
use engine_ecs::{Component, Entity, World};
use engine_reflect::Reflect;
use engine_scene::{SceneAppExt, SceneDoc, SceneKey, TypeRegistry};

pub use commands::{
    SaveList, SaveRead, SaveWrite, SceneLoad, SceneStatus, SceneUnload, StateGet, StateSet,
};

/// 씬을 바꿔도 남는 엔티티 (자식 포함). Unity의 `DontDestroyOnLoad`.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct Persistent;

/// 저장 슬롯에 들어가는 엔티티 (등록된 컴포넌트 전부).
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct Saved;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Request {
    Load(String),
    Add(String),
    Unload(String),
}

/// 씬 바꾸기·덧붙이기. 요청은 프레임 끝에 처리한다 (UE `OpenLevel`·레벨 스트리밍).
#[derive(Debug, Default)]
pub struct SceneFlow {
    /// 바꿔 넣은 씬 (에셋 폴더 기준 경로)
    pub current: Option<String>,
    /// 덧붙인 씬 → 그 씬이 만든 엔티티
    pub added: BTreeMap<String, Vec<Entity>>,
    /// 마지막 처리 오류
    pub error: Option<String>,
    pending: Vec<Request>,
}

impl SceneFlow {
    /// 지금 씬을 지우고 `path`를 읽는다 (`Persistent`는 남김).
    pub fn load(&mut self, path: impl Into<String>) {
        self.pending.push(Request::Load(path.into()));
    }

    /// 지금 씬에 `path`를 덧붙인다 (메뉴·결과 화면).
    pub fn add(&mut self, path: impl Into<String>) {
        self.pending.push(Request::Add(path.into()));
    }

    /// 덧붙인 씬을 뺀다.
    pub fn unload(&mut self, path: impl Into<String>) {
        self.pending.push(Request::Unload(path.into()));
    }
}

/// 게임 흐름 상태 (예: `title` → `play` → `over`). `set`은 다음 프레임 시작에 적용된다.
#[derive(Debug, Clone, Default)]
pub struct GameState {
    current: String,
    previous: String,
    next: Option<String>,
    entered: bool,
}

impl GameState {
    /// 지금 상태.
    #[must_use]
    pub fn get(&self) -> &str {
        &self.current
    }

    /// 지금 상태가 `name`인지.
    #[must_use]
    pub fn is(&self, name: &str) -> bool {
        self.current == name
    }

    /// 이번 프레임에 `name`으로 막 들어왔는지.
    #[must_use]
    pub fn just_entered(&self, name: &str) -> bool {
        self.entered && self.current == name
    }

    /// 바로 전 상태.
    #[must_use]
    pub fn previous(&self) -> &str {
        &self.previous
    }

    /// 다음 프레임에 `name`으로 바꾼다.
    pub fn set(&mut self, name: impl Into<String>) {
        self.next = Some(name.into());
    }

    fn advance(&mut self) {
        self.entered = false;
        if let Some(next) = self.next.take()
            && next != self.current
        {
            self.previous = std::mem::replace(&mut self.current, next);
            self.entered = true;
        }
    }
}

/// 저장 슬롯 폴더 (기본 `saved/saves`, 로그 폴더 옆).
#[derive(Debug, Clone)]
pub struct SaveDir(pub PathBuf);

/// 게임 흐름 기능: `Persistent`·`Saved` 등록, 씬 요청 처리, 상태 전환, `scene`·`state`·`save.*` 명령.
#[derive(Debug, Clone, Copy, Default)]
pub struct FlowPlugin;

impl Plugin for FlowPlugin {
    fn build(&self, app: &mut App) {
        let dir = app
            .world()
            .resource::<AppArgs>()
            .and_then(|a| a.log_dir.parent().map(|p| p.join("saves")))
            .unwrap_or_else(|| PathBuf::from("saved/saves"));
        app.register_component::<Persistent>()
            .register_component::<Saved>()
            .insert_resource(SceneFlow::default())
            .insert_resource(GameState::default())
            .insert_resource(SaveDir(dir))
            .register_command::<SceneLoad>()
            .register_command::<SceneUnload>()
            .register_command::<SceneStatus>()
            .register_command::<StateSet>()
            .register_command::<StateGet>()
            .register_command::<SaveWrite>()
            .register_command::<SaveRead>()
            .register_command::<SaveList>()
            .add_systems(Stage::First, advance_state)
            .add_systems(Stage::Last, apply_scene_requests);
        #[cfg(feature = "script")]
        script::install(app);
    }
}

fn advance_state(world: &mut World) {
    if let Some(state) = world.resource_mut::<GameState>() {
        state.advance();
    }
}

fn asset_path(world: &World, path: &str) -> PathBuf {
    world
        .resource::<AssetServer>()
        .map_or_else(|| PathBuf::from("assets").join(path), |a| a.path(path))
}

fn kept(world: &World, entity: Entity) -> bool {
    let mut cursor = Some(entity);
    for _ in 0..=world.entity_count() {
        let Some(e) = cursor else {
            return false;
        };
        if world.has::<Persistent>(e) {
            return true;
        }
        cursor = world.parent(e);
    }
    false
}

/// 씬 요청을 처리한다 (`Last`, 독점 시스템).
pub fn apply_scene_requests(world: &mut World) {
    let requests = world
        .resource_mut::<SceneFlow>()
        .map_or_else(Vec::new, |f| std::mem::take(&mut f.pending));
    for request in requests {
        let result = match &request {
            Request::Load(path) => load(world, path),
            Request::Add(path) => add(world, path),
            Request::Unload(path) => {
                unload(world, path);
                Ok(())
            }
        };
        if let Err(error) = &result {
            tracing::error!(?request, %error, "씬 요청 실패");
        }
        if let Some(flow) = world.resource_mut::<SceneFlow>() {
            flow.error = result.err();
        }
    }
}

fn load(world: &mut World, path: &str) -> Result<(), String> {
    let file = asset_path(world, path);
    let text =
        engine_platform::fs::read_text(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    SceneDoc::parse(&text).map_err(|e| format!("{path}: {e}"))?;
    let registry = world
        .remove_resource::<TypeRegistry>()
        .ok_or("TypeRegistry가 없습니다")?;
    let targets: Vec<Entity> = world
        .iter_entities()
        .filter(|&e| {
            !world.has::<engine_scene::Transient>(e)
                && (world.has::<SceneKey>(e) || registry.iter().any(|r| r.present(world, e)))
                && !kept(world, e)
        })
        .collect();
    world.insert_resource(registry);
    for e in targets {
        world.despawn(e);
    }
    engine_scene::load_scene(world, &text).map_err(|e| format!("{path}: {e}"))?;
    if let Some(flow) = world.resource_mut::<SceneFlow>() {
        flow.current = Some(path.to_owned());
        flow.added.clear();
    }
    tracing::info!(path, "씬 바꿈");
    Ok(())
}

fn add(world: &mut World, path: &str) -> Result<(), String> {
    let file = asset_path(world, path);
    let report = engine_scene::load_scene_file(world, &file)?;
    if let Some(flow) = world.resource_mut::<SceneFlow>() {
        flow.added.insert(
            path.to_owned(),
            report.entities.into_iter().map(|(_, e)| e).collect(),
        );
    }
    Ok(())
}

fn unload(world: &mut World, path: &str) {
    let entities = world
        .resource_mut::<SceneFlow>()
        .and_then(|f| f.added.remove(path))
        .unwrap_or_default();
    for e in entities {
        world.despawn_recursive(e);
    }
}

fn slot_file(world: &World, slot: &str) -> Result<PathBuf, String> {
    if slot.is_empty()
        || !slot
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '-')
    {
        return Err(format!("슬롯 이름은 글자·숫자·`_`·`-`만 (`{slot}`)"));
    }
    let dir = world
        .resource::<SaveDir>()
        .map_or_else(|| PathBuf::from("saved/saves"), |d| d.0.clone());
    Ok(dir.join(format!("{slot}.save.ron")))
}

/// `Saved` 엔티티를 슬롯에 쓴다. 쓴 엔티티 수.
///
/// # Errors
/// 슬롯 이름이 잘못됐거나 파일을 쓸 수 없으면.
pub fn save_slot(world: &World, slot: &str) -> Result<usize, String> {
    let file = slot_file(world, slot)?;
    let registry = world
        .resource::<TypeRegistry>()
        .ok_or("TypeRegistry가 없습니다")?;
    let doc = engine_scene::snapshot_where(world, registry, |e| world.has::<Saved>(e));
    engine_platform::fs::write_output_file(&file, doc.to_ron().as_bytes())
        .map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(doc.entities.len())
}

/// 슬롯을 읽어 같은 씬 키의 엔티티에 값을 넣는다 (없으면 만든다). 넣은 엔티티 수.
///
/// # Errors
/// 슬롯이 없거나 형식이 잘못됐으면.
pub fn load_slot(world: &mut World, slot: &str) -> Result<usize, String> {
    let file = slot_file(world, slot)?;
    let text =
        engine_platform::fs::read_text(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let doc = SceneDoc::parse(&text).map_err(|e| format!("{slot}: {e}"))?;
    let registry = world
        .remove_resource::<TypeRegistry>()
        .ok_or("TypeRegistry가 없습니다")?;
    let result = apply_doc(world, &registry, &doc);
    world.insert_resource(registry);
    result
}

fn apply_doc(world: &mut World, registry: &TypeRegistry, doc: &SceneDoc) -> Result<usize, String> {
    let by_key: BTreeMap<String, Entity> = world
        .query::<(Entity, &SceneKey)>()
        .map(|(e, k)| (k.key.clone(), e))
        .collect();
    let mut missing = SceneDoc::default();
    let mut count = 0;
    for entity in &doc.entities {
        let Some(&target) = by_key.get(&entity.key) else {
            missing.entities.push(entity.clone());
            continue;
        };
        for (name, value) in &entity.components {
            let Some(r) = registry.get(name) else {
                continue;
            };
            let full = engine_scene::prefab::merge(r.default_value(), value);
            r.insert(world, target, &full)
                .map_err(|e| format!("{}.{name}: {e}", entity.key))?;
        }
        count += 1;
    }
    if !missing.entities.is_empty() {
        count += engine_scene::spawn_scene(world, registry, &missing)
            .map_err(|e| e.to_string())?
            .entities
            .len();
    }
    Ok(count)
}

/// 저장 슬롯 이름 목록.
#[must_use]
pub fn list_slots(world: &World) -> Vec<String> {
    let dir = world
        .resource::<SaveDir>()
        .map_or_else(|| PathBuf::from("saved/saves"), |d| d.0.clone());
    engine_platform::fs::list_files(Path::new(&dir))
        .unwrap_or_default()
        .into_iter()
        .filter_map(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_suffix(".save.ron"))
                .map(str::to_owned)
        })
        .collect()
}

#[cfg(test)]
mod tests;
