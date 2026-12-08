//! 게임 흐름: 씬 바꾸기·덧붙이기(`SceneFlow`), 문자열 상태(`GameState`), 저장 슬롯(`Saved`).

mod commands;
mod loading;
#[cfg(feature = "script")]
mod script;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use engine_app::{App, AppArgs, Plugin, Stage};
use engine_asset::AssetServer;
use engine_command::CommandAppExt;
use engine_ecs::{Component, Entity, Name, World};
use engine_reflect::Reflect;
use engine_scene::{SceneAppExt, SceneDoc, SceneKey, TypeRegistry};

pub use commands::{
    SaveList, SaveRead, SaveWrite, SceneLoad, SceneStatus, SceneUnload, StateGet, StateSet,
};
pub use loading::{LoadPhase, Loading, SceneChange, SceneProgress};

/// 씬을 바꿔도 남는 엔티티 (자식 포함). Unity의 `DontDestroyOnLoad`.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct Persistent;

/// 저장 슬롯에 들어가는 엔티티 (등록된 컴포넌트 전부).
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct Saved;

#[derive(Debug, Clone, PartialEq)]
enum Request {
    Load(String),
    Change(SceneChange),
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
    /// 진행 중인 페이드·백그라운드 바꾸기
    pub loading: Option<Loading>,
    pending: Vec<Request>,
}

impl SceneFlow {
    /// 지금 씬을 지우고 `path`를 읽는다 (`Persistent`는 남김).
    pub fn load(&mut self, path: impl Into<String>) {
        self.pending.push(Request::Load(path.into()));
    }

    /// 페이드·백그라운드 읽기·로딩 화면을 정해 씬을 바꾼다 (`SceneChange::to(path).fade(0.6)`).
    pub fn change(&mut self, change: SceneChange) {
        self.pending.push(Request::Change(change));
    }

    /// 바꾸는 중인지 (페이드·읽기).
    #[must_use]
    pub fn is_loading(&self) -> bool {
        self.loading.is_some()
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

/// 저장 파일 버전과 옛 버전 파일을 고치는 함수 (UE `SaveGame` 버전·유니티 마이그레이션).
#[derive(Debug, Clone)]
pub struct SaveVersion {
    /// 지금 게임이 쓰는 버전
    pub current: u32,
    migrations: Vec<(u32, Migration)>,
}

/// 저장 문서를 한 버전 올리는 함수 (`from` → `from + 1`).
pub type Migration = fn(&mut SceneDoc) -> Result<(), String>;

impl Default for SaveVersion {
    fn default() -> Self {
        Self::new(1)
    }
}

impl SaveVersion {
    /// 지금 버전.
    #[must_use]
    pub fn new(current: u32) -> Self {
        Self {
            current: current.max(1),
            migrations: Vec::new(),
        }
    }

    /// `from` 버전 파일을 `from + 1`로 고치는 함수를 더한다.
    #[must_use]
    pub fn migrate(mut self, from: u32, migration: Migration) -> Self {
        self.migrations.push((from, migration));
        self
    }
}

/// 저장 파일 머리 (`__save` 엔티티): 버전.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct SaveInfo {
    /// 저장할 때의 `SaveVersion.current`
    pub version: u32,
}

/// 저장 파일 머리 엔티티의 키.
pub const SAVE_INFO_KEY: &str = "__save";

/// 슬롯을 읽은 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlotLoad {
    /// 값을 넣은 엔티티 수
    pub entities: usize,
    /// 파일의 버전 (머리가 없던 옛 파일은 1)
    pub version: u32,
    /// 고친 버전 수
    pub migrated: u32,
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
            .register_component::<SceneProgress>()
            .register_component::<SaveInfo>()
            .insert_resource(SaveVersion::default())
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
            .add_systems(Stage::Last, apply_scene_requests)
            .add_systems(Stage::Last, loading::drive);
        #[cfg(feature = "script")]
        script::install(app);
    }
}

fn advance_state(world: &mut World) {
    if let Some(state) = world.resource_mut::<GameState>() {
        state.advance();
    }
}

pub(crate) fn asset_path(world: &World, path: &str) -> PathBuf {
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
            Request::Change(change) if change.fade <= 0.0 && !change.background => {
                load(world, &change.path)
            }
            Request::Change(change) => {
                let flow = world.resource_mut::<SceneFlow>();
                match flow {
                    Some(flow) if flow.loading.is_none() => {
                        flow.loading = Some(Loading::new(change.clone()));
                        Ok(())
                    }
                    _ => Err(format!(
                        "이미 씬을 바꾸는 중이라 {}를 건너뜁니다",
                        change.path
                    )),
                }
            }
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
    replace_scene(world, path, &text)
}

/// 지금 씬의 엔티티(`Persistent`와 그 자식, `Transient` 빼고)를 지운다.
pub(crate) fn clear_scene(world: &mut World) -> Result<(), String> {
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
    Ok(())
}

fn persistent_names(world: &mut World) -> Vec<String> {
    world
        .query::<(&Persistent, &Name)>()
        .map(|(_, n)| n.as_str().to_owned())
        .collect()
}

/// 씬을 다시 읽을 때 이미 남아 있는 `Persistent`와 이름이 같은 새 `Persistent`는 만들지 않은 것으로 한다.
fn drop_duplicates(world: &mut World, kept: &[String], spawned: &[(String, Entity)]) {
    for (key, entity) in spawned {
        let duplicate = world.has::<Persistent>(*entity)
            && world
                .get::<Name>(*entity)
                .is_some_and(|n| kept.iter().any(|k| k == n.as_str()));
        if duplicate {
            tracing::debug!(key, "이미 남아 있는 Persistent — 새로 읽은 것을 버림");
            world.despawn_recursive(*entity);
        }
    }
}

/// 지금 씬(`Persistent` 아닌 것)을 지우고 `text`를 읽어 넣는다.
pub(crate) fn replace_scene(world: &mut World, path: &str, text: &str) -> Result<(), String> {
    SceneDoc::parse(text).map_err(|e| format!("{path}: {e}"))?;
    clear_scene(world)?;
    let kept = persistent_names(world);
    let report = engine_scene::load_scene(world, text).map_err(|e| format!("{path}: {e}"))?;
    drop_duplicates(world, &kept, &report.entities);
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
    let mut doc = engine_scene::snapshot_where(world, registry, |e| world.has::<Saved>(e));
    let version = world.resource::<SaveVersion>().map_or(1, |v| v.current);
    doc.entities.push(engine_scene::SceneEntityDoc::new(
        SAVE_INFO_KEY,
        vec![(
            "SaveInfo".to_owned(),
            engine_reflect::Value::Struct(vec![(
                "version".to_owned(),
                engine_reflect::Value::Int(i128::from(version)),
            )]),
        )],
    ));
    engine_platform::fs::write_output_file(&file, doc.to_ron().as_bytes())
        .map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(doc.entities.len() - 1)
}

/// 슬롯을 읽어 같은 씬 키의 엔티티에 값을 넣는다 (없으면 만든다). 넣은 엔티티 수.
///
/// # Errors
/// 슬롯이 없거나 형식이 잘못됐거나 더 새 버전 파일이면.
pub fn load_slot(world: &mut World, slot: &str) -> Result<usize, String> {
    load_slot_report(world, slot).map(|r| r.entities)
}

/// [`load_slot`]과 같고 파일 버전·고친 수까지 돌려준다. 옛 버전은 `SaveVersion`의 함수로 차례로 고친다.
///
/// # Errors
/// 슬롯이 없거나 형식이 잘못됐거나 더 새 버전이거나 고치는 함수가 실패하면.
pub fn load_slot_report(world: &mut World, slot: &str) -> Result<SlotLoad, String> {
    let file = slot_file(world, slot)?;
    let text =
        engine_platform::fs::read_text(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let mut doc = SceneDoc::parse(&text).map_err(|e| format!("{slot}: {e}"))?;
    let version = take_version(&mut doc);
    let versions = world.resource::<SaveVersion>().cloned().unwrap_or_default();
    if version > versions.current {
        return Err(format!(
            "{slot}: 더 새 버전({version}) 저장입니다 (게임은 {})",
            versions.current
        ));
    }
    for from in version..versions.current {
        for (_, migration) in versions.migrations.iter().filter(|(f, _)| *f == from) {
            migration(&mut doc).map_err(|e| format!("{slot}: 버전 {from} → {}: {e}", from + 1))?;
        }
    }
    let registry = world
        .remove_resource::<TypeRegistry>()
        .ok_or("TypeRegistry가 없습니다")?;
    let result = apply_doc(world, &registry, &doc);
    world.insert_resource(registry);
    Ok(SlotLoad {
        entities: result?,
        version,
        migrated: versions.current - version,
    })
}

/// 머리 엔티티를 빼고 버전을 읽는다 (없으면 1).
fn take_version(doc: &mut SceneDoc) -> u32 {
    let Some(index) = doc.entities.iter().position(|e| e.key == SAVE_INFO_KEY) else {
        return 1;
    };
    let head = doc.entities.remove(index);
    head.components
        .iter()
        .find(|(name, _)| name == "SaveInfo")
        .and_then(|(_, v)| match v {
            engine_reflect::Value::Struct(fields) => fields.iter().find(|(n, _)| n == "version"),
            _ => None,
        })
        .and_then(|(_, v)| match v {
            engine_reflect::Value::Int(i) => u32::try_from(*i).ok(),
            _ => None,
        })
        .unwrap_or(1)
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
            let full = if matches!(value, engine_reflect::Value::Unit) {
                r.default_value().clone()
            } else {
                engine_scene::prefab::merge(r.default_value(), value)
            };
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
