//! 에셋 시스템: UID + 경로 참조, `.meta` 사이드카, 로딩, 임포트 캐시, 핫 리로드.

mod commands;
mod image;
mod index;
mod meta;
mod watch;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};

use engine_app::{App, AppArgs, Plugin, Stage};
use engine_command::CommandAppExt;
use engine_ecs::World;
use engine_reflect::__private::{field, struct_fields};
use engine_reflect::{FieldInfo, Reflect, ReflectError, TypeInfo, TypeKind, Value};

pub use commands::{AssetList, AssetReload, AssetRescan};
pub use image::{Image, decode_png};
pub use index::{
    AssetIndex, GRAPH_SUFFIXES, IndexEntry, IndexIssue, PARTICLE_SUFFIX, PREFAB_SUFFIX,
    SHEET_SUFFIX, SKELETON_SUFFIX, meta_path, relative,
};
pub use meta::{Filter, ImageSettings, META_FORMAT, MetaFile, new_uid};

use crate::watch::Watcher;

/// 씬·컴포넌트에 저장하는 에셋 참조: UID(바뀌지 않음) + 경로(사람·AI가 읽음).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct AssetRef {
    /// 바뀌지 않는 ID (없으면 경로로 찾는다).
    pub uid: Option<String>,
    /// 에셋 폴더 기준 경로.
    pub path: String,
}

impl AssetRef {
    /// 경로만으로 만든다 (UID는 로드 시 찾는다).
    #[must_use]
    pub fn path(path: impl Into<String>) -> Self {
        Self {
            uid: None,
            path: path.into(),
        }
    }
}

impl Reflect for AssetRef {
    fn type_info() -> TypeInfo {
        static FIELDS: &[FieldInfo] = &[
            FieldInfo {
                name: "uid",
                type_name: "Option<String>",
                docs: "바뀌지 않는 에셋 ID (.meta의 uid). 없으면 경로로 찾는다",
                type_info: <Option<String> as Reflect>::type_info,
            },
            FieldInfo {
                name: "path",
                type_name: "String",
                docs: "에셋 폴더 기준 경로 (예: images/ship.png)",
                type_info: <String as Reflect>::type_info,
            },
        ];
        TypeInfo {
            name: "Asset",
            type_path: "engine_asset::AssetRef",
            docs: "에셋 참조: UID + 경로",
            kind: TypeKind::Struct(FIELDS),
        }
    }

    fn to_value(&self) -> Value {
        // `uid` 칸은 `None`이어도 둔다: `fill_defaults`가 모르는 필드로 버리지 않게.
        let uid = self
            .uid
            .as_ref()
            .map_or(Value::Option(None), |uid| Value::String(uid.clone()));
        Value::Struct(vec![
            ("uid".to_owned(), uid),
            ("path".to_owned(), Value::String(self.path.clone())),
        ])
    }

    fn from_value(value: &Value) -> Result<Self, ReflectError> {
        if let Value::String(path) = value {
            return Ok(Self::path(path.clone()));
        }
        let fields = struct_fields(value, "Asset")?;
        let uid = match fields.iter().find(|(k, _)| k == "uid") {
            Some(_) => field::<Option<String>>(fields, "uid", "Asset")?,
            None => None,
        }
        .filter(|uid| !uid.is_empty()); // 빈 uid = 없음 (기본값 틀에서 채워진 경우)
        Ok(Self {
            uid,
            path: field(fields, "path", "Asset")?,
        })
    }
}

/// 실행 중 에셋을 가리키는 번호 (UID의 해시).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AssetId(pub u64);

impl AssetId {
    /// UID에서 만든다 (FNV-1a).
    #[must_use]
    pub fn from_uid(uid: &str) -> Self {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for byte in uid.bytes() {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
        Self(hash.max(1))
    }
}

/// 불러온 에셋 저장소 리소스 (`Assets<Image>` 등).
#[derive(Debug)]
pub struct Assets<T> {
    items: HashMap<AssetId, T>,
}

impl<T> Default for Assets<T> {
    fn default() -> Self {
        Self {
            items: HashMap::new(),
        }
    }
}

impl<T> Assets<T> {
    /// 찾는다.
    #[must_use]
    pub fn get(&self, id: AssetId) -> Option<&T> {
        self.items.get(&id)
    }

    /// 넣는다 (같은 번호가 있으면 바꾼다).
    pub fn insert(&mut self, id: AssetId, item: T) {
        self.items.insert(id, item);
    }

    /// 모든 항목 (순서는 정해지지 않음).
    pub fn iter(&self) -> impl Iterator<Item = (AssetId, &T)> + '_ {
        self.items.iter().map(|(id, item)| (*id, item))
    }

    /// 불러온 수.
    #[must_use]
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// 비었는지.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

/// 로딩 상태.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadState {
    /// 백그라운드에서 읽는 중.
    Loading,
    /// 불러옴.
    Loaded,
    /// 실패 (원인).
    Failed(String),
}

/// 로딩 방식.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadMode {
    /// 요청한 자리에서 바로 (헤드리스: 결정적).
    Sync,
    /// 백그라운드 스레드 (창 모드: 프레임이 멈추지 않음).
    Async,
}

struct Job {
    id: AssetId,
    source: PathBuf,
    cache: PathBuf,
    settings: ImageSettings,
}

type Done = (AssetId, Result<image::Imported, String>);

struct Loader {
    /// 로딩 스레드로 보내는 길 (스레드를 만들 수 없으면 `None` → 바로 읽음)
    jobs: Option<mpsc::Sender<Job>>,
    done: Arc<Mutex<Vec<Done>>>,
}

/// 에셋 서버 리소스: 색인, 로딩 상태, 감시기.
pub struct AssetServer {
    root: PathBuf,
    cache_dir: PathBuf,
    index: AssetIndex,
    states: HashMap<AssetId, LoadState>,
    mode: LoadMode,
    loader: Option<Loader>,
    watcher: Option<Watcher>,
    warned: HashSet<String>,
    /// 바뀐 비이미지 에셋 ([`AssetServer::take_changed`]로 가져간다).
    changed: Vec<AssetId>,
}

impl AssetServer {
    /// `root`(에셋 폴더)를 색인한다. `.meta`가 없는 소스에는 새로 만든다.
    #[must_use]
    pub fn new(root: PathBuf, mode: LoadMode, watch: bool) -> Self {
        let index = match AssetIndex::scan(&root, true) {
            Ok(index) => index,
            Err(error) => {
                tracing::warn!(%error, "에셋 폴더를 읽을 수 없습니다");
                AssetIndex::default()
            }
        };
        for created in &index.created {
            tracing::info!(path = %created, "새 .meta를 만들었습니다 (git에 함께 커밋하세요)");
        }
        for issue in &index.issues {
            tracing::warn!(path = %issue.path, "에셋 문제: {}", issue.message);
        }
        tracing::info!(root = %root.display(), assets = index.len(), ?mode, watch, "에셋 색인");
        let cache_dir = root
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join(".cache/imported");
        Self {
            root,
            cache_dir,
            index,
            states: HashMap::new(),
            mode,
            loader: None,
            watcher: if watch { Watcher::start() } else { None },
            warned: HashSet::new(),
            changed: Vec::new(),
        }
    }

    /// 에셋 폴더.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// 에셋 폴더 기준 경로 → 실제 경로.
    #[must_use]
    pub fn path(&self, relative: &str) -> PathBuf {
        self.root.join(relative)
    }

    /// 월드의 에셋 서버 기준 실제 경로 (서버가 없으면 `assets` 폴더).
    #[must_use]
    pub fn resolve_path(world: &World, relative: &str) -> PathBuf {
        world.resource::<Self>().map_or_else(
            || PathBuf::from("assets").join(relative),
            |s| s.path(relative),
        )
    }

    /// 색인.
    #[must_use]
    pub fn index(&self) -> &AssetIndex {
        &self.index
    }

    /// 로딩 상태.
    #[must_use]
    pub fn state(&self, id: AssetId) -> Option<&LoadState> {
        self.states.get(&id)
    }

    fn warn_once(&mut self, key: String, message: &str) {
        if self.warned.insert(key.clone()) {
            tracing::warn!(target: "asset", reference = %key, "{message}");
        }
    }

    /// 참조를 에셋 번호로 바꾼다 (UID 우선, 없으면 경로, 하위 에셋은 `uid#이름`).
    pub fn resolve(&mut self, reference: &AssetRef) -> Option<AssetId> {
        if let Some((outer_path, name)) = reference.path.split_once('#') {
            let outer = AssetRef {
                uid: reference
                    .uid
                    .as_ref()
                    .and_then(|u| u.split_once('#'))
                    .map(|(u, _)| u.to_owned()),
                path: outer_path.to_owned(),
            };
            let outer_id = self.resolve(&outer)?;
            let uid = self.entry_for(outer_id)?.uid.clone();
            return Some(AssetId::from_uid(&format!("{uid}#{name}")));
        }
        if let Some(uid) = &reference.uid
            && let Some(entry) = self.index.by_uid(uid)
        {
            if entry.path != reference.path {
                let actual = entry.path.clone();
                self.warn_once(
                    format!("{uid}:{}", reference.path),
                    &format!(
                        "경로가 바뀌었습니다: 참조는 `{}`, 실제는 `{actual}` (UID로 찾음). `rengine asset check --fix`로 갱신",
                        reference.path
                    ),
                );
            }
            return Some(AssetId::from_uid(uid));
        }
        if let Some(entry) = self.index.by_path(&reference.path) {
            let uid = entry.uid.clone();
            if reference.uid.is_some() {
                self.warn_once(
                    reference.path.clone(),
                    &format!("UID를 찾지 못해 경로로 찾았습니다 (실제 UID {uid})"),
                );
            }
            return Some(AssetId::from_uid(&uid));
        }
        self.warn_once(
            reference.path.clone(),
            "에셋을 찾을 수 없습니다 (UID·경로 모두). `rengine asset check`로 확인하세요",
        );
        None
    }

    fn entry_for(&self, id: AssetId) -> Option<&IndexEntry> {
        self.index.iter().find(|e| AssetId::from_uid(&e.uid) == id)
    }

    /// 에셋 번호의 색인 항목 (UID·현재 경로·임포터).
    #[must_use]
    pub fn entry(&self, id: AssetId) -> Option<&IndexEntry> {
        self.entry_for(id)
    }

    /// 에셋의 원본 텍스트를 읽는다 (스크립트 등). 감시 중이면 핫 리로드 대상에 넣는다.
    ///
    /// # Errors
    /// 색인에 없거나 파일을 읽을 수 없으면 원인.
    pub fn read_text(&mut self, id: AssetId) -> Result<String, String> {
        let entry = self
            .entry_for(id)
            .ok_or_else(|| "색인에 없는 에셋".to_owned())?;
        let path = self.root.join(&entry.path);
        if let Some(watcher) = &self.watcher {
            watcher.watch(id, path.clone());
        }
        engine_platform::fs::read_text(&path).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// 에셋의 원본 바이트를 읽는다 (glTF 등). 감시 중이면 핫 리로드 대상에 넣는다.
    ///
    /// # Errors
    /// 색인에 없거나 파일을 읽을 수 없으면 원인.
    pub fn read_bytes(&mut self, id: AssetId) -> Result<(Vec<u8>, PathBuf), String> {
        let entry = self
            .entry_for(id)
            .ok_or_else(|| "색인에 없는 에셋".to_owned())?;
        let path = self.root.join(&entry.path);
        if let Some(watcher) = &self.watcher {
            watcher.watch(id, path.clone());
        }
        let bytes = engine_platform::fs::read_bytes(&path)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        Ok((bytes, path))
    }

    /// 에셋 파일을 감시 대상에 넣는다 (감시가 꺼져 있으면 아무것도 하지 않는다).
    pub fn watch(&mut self, id: AssetId) {
        let Some(path) = self.entry_for(id).map(|e| self.root.join(&e.path)) else {
            return;
        };
        if let Some(watcher) = &self.watcher {
            watcher.watch(id, path);
        }
    }

    /// 바뀐 에셋 중 `importer`(예: `"script"`)인 것을 가져간다 (핫 리로드).
    pub fn take_changed(&mut self, importer: &str) -> Vec<AssetId> {
        let mut taken = Vec::new();
        let mut index = 0;
        while index < self.changed.len() {
            let id = self.changed[index];
            if self.entry_for(id).is_some_and(|e| e.importer == importer) {
                taken.push(self.changed.swap_remove(index));
            } else {
                index += 1;
            }
        }
        taken
    }

    /// 아직 불러오지 않았으면 불러온다 (동기 모드는 바로, 비동기는 백그라운드로).
    pub fn request(&mut self, id: AssetId, images: &mut Assets<Image>) {
        if !self.states.contains_key(&id) {
            self.load(id, images);
        }
    }

    /// 다시 불러온다. 이미지가 아닌 에셋은 바뀐 목록에 넣는다.
    pub fn reload(&mut self, id: AssetId, images: &mut Assets<Image>) {
        match self.entry_for(id).map(|e| e.importer.as_str()) {
            Some("image") | None => {
                self.states.remove(&id);
                self.load(id, images);
            }
            Some(_) => {
                if !self.changed.contains(&id) {
                    self.changed.push(id);
                }
            }
        }
    }

    fn load(&mut self, id: AssetId, images: &mut Assets<Image>) {
        let Some(entry) = self.entry_for(id).cloned() else {
            self.states
                .insert(id, LoadState::Failed("색인에 없는 에셋".to_owned()));
            return;
        };
        let job = Job {
            id,
            source: self.root.join(&entry.path),
            cache: self.cache_dir.join(format!("{}.rgba", entry.uid)),
            settings: entry.settings,
        };
        if let Some(watcher) = &self.watcher {
            watcher.watch(id, job.source.clone());
        }
        let threaded = self.mode == LoadMode::Async
            && self.loader.get_or_insert_with(start_loader).jobs.is_some();
        if threaded {
            self.states.insert(id, LoadState::Loading);
            if let Some(Loader {
                jobs: Some(jobs), ..
            }) = &self.loader
                && jobs.send(job).is_err()
            {
                self.states
                    .insert(id, LoadState::Failed("로딩 스레드가 멈췄습니다".to_owned()));
            }
        } else {
            // 동기 모드이거나 스레드를 만들 수 없을 때 (웹) 바로 읽는다.
            let result = image::import(&job.source, &job.cache, job.settings);
            self.finish(id, result, job.settings, images);
        }
    }

    fn finish(
        &mut self,
        id: AssetId,
        result: Result<image::Imported, String>,
        settings: ImageSettings,
        images: &mut Assets<Image>,
    ) {
        let path = self
            .entry_for(id)
            .map_or_else(String::new, |e| e.path.clone());
        match result {
            Ok(imported) => {
                let version = images.get(id).map_or(1, |old| old.version + 1);
                tracing::debug!(
                    path,
                    width = imported.width,
                    height = imported.height,
                    cache = imported.from_cache,
                    version,
                    "이미지 로드"
                );
                if version > 1 {
                    tracing::info!(target: "asset", path, version, "핫 리로드");
                }
                images.insert(
                    id,
                    Image {
                        width: imported.width,
                        height: imported.height,
                        rgba: imported.rgba.into(),
                        settings,
                        version,
                    },
                );
                self.states.insert(id, LoadState::Loaded);
            }
            Err(error) => {
                tracing::warn!(target: "asset", path, %error, "이미지를 불러올 수 없습니다");
                self.states.insert(id, LoadState::Failed(error));
            }
        }
    }

    /// 프레임 시작: 백그라운드 결과를 받고, 바뀐 파일을 다시 불러온다.
    pub fn poll(&mut self, images: &mut Assets<Image>) {
        let done: Vec<Done> = self.loader.as_ref().map_or_else(Vec::new, |l| {
            std::mem::take(&mut *l.done.lock().unwrap_or_else(PoisonError::into_inner))
        });
        for (id, result) in done {
            let settings = self
                .entry_for(id)
                .map_or_else(ImageSettings::default, |e| e.settings);
            self.finish(id, result, settings, images);
        }
        let Some(watcher) = &self.watcher else {
            return;
        };
        let (changed, missing) = watcher.take();
        if missing {
            self.rescan();
        }
        for id in changed {
            if self.entry_for(id).is_some() {
                self.reload(id, images);
            }
        }
    }

    /// 에셋 폴더를 다시 색인한다.
    pub fn rescan(&mut self) {
        match AssetIndex::scan(&self.root, true) {
            Ok(index) => {
                for entry in index.iter() {
                    if let Some(old) = self.index.by_uid(&entry.uid)
                        && old.path != entry.path
                    {
                        tracing::info!(target: "asset", uid = %entry.uid, from = %old.path, to = %entry.path, "에셋 이동 감지 (UID 유지)");
                        if let Some(watcher) = &self.watcher {
                            watcher
                                .watch(AssetId::from_uid(&entry.uid), self.root.join(&entry.path));
                        }
                    }
                }
                self.index = index;
                self.warned.clear();
            }
            Err(error) => tracing::warn!(%error, "에셋 폴더를 다시 읽을 수 없습니다"),
        }
    }
}

fn start_loader() -> Loader {
    let (jobs, receiver) = mpsc::channel::<Job>();
    let done = Arc::new(Mutex::new(Vec::new()));
    let out = Arc::clone(&done);
    let started = engine_platform::thread::spawn_named("asset-loader", move || {
        for job in receiver {
            let result = image::import(&job.source, &job.cache, job.settings);
            out.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push((job.id, result));
        }
    });
    if let Err(error) = started {
        tracing::warn!(%error, "에셋 로딩 스레드를 시작할 수 없어 바로 읽습니다");
        return Loader { jobs: None, done };
    }
    Loader {
        jobs: Some(jobs),
        done,
    }
}

/// 에셋 기능: 색인, 로딩·파일 변경 반영, `asset.*` 명령.
#[derive(Debug, Clone, Copy, Default)]
pub struct AssetPlugin;

impl Plugin for AssetPlugin {
    fn build(&self, app: &mut App) {
        let args = app
            .world()
            .resource::<AppArgs>()
            .cloned()
            .unwrap_or_default();
        let mode = if args.headless {
            LoadMode::Sync
        } else {
            LoadMode::Async
        };
        let watch = !args.headless || args.remote.is_some();
        app.insert_resource(AssetServer::new(args.assets.clone(), mode, watch))
            .insert_resource(Assets::<Image>::default())
            .add_systems(Stage::First, poll_assets)
            .register_command::<AssetList>()
            .register_command::<AssetReload>()
            .register_command::<AssetRescan>();
    }
}

fn poll_assets(world: &mut World) {
    let (Some(mut server), Some(mut images)) = (
        world.remove_resource::<AssetServer>(),
        world.remove_resource::<Assets<Image>>(),
    ) else {
        return;
    };
    server.poll(&mut images);
    world.insert_resource(server);
    world.insert_resource(images);
}

#[cfg(test)]
mod tests;
