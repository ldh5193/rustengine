//! 에셋 시스템 (설계 §4.6, §4.7): **UID + 경로** 참조, `.meta` 사이드카, 로딩, 임포트 캐시, 핫 리로드.
//!
//! ```text
//! 씬 파일:   "Sprite": (image: (uid: "img_91be04d2", path: "images/ship.png"))
//!                                  │                     │
//!                 1순위: UID로 찾음 ┘                     └ 2순위: UID가 없거나 모르면 경로로 (경고)
//! assets/images/ship.png.meta:  (uid: "img_91be04d2", settings: (srgb: true, filter: Nearest))
//! ```
//!
//! | 상황 | 결과 |
//! |---|---|
//! | 파일 이름을 바꿈 (`.meta`도 같이) | UID로 찾는다 — 씬은 그대로 동작, "경로가 바뀌었다" 경고 한 번. `rengine asset check --fix`로 경로 갱신 |
//! | `rengine asset mv`로 옮김 | 파일·`.meta`를 옮기고 모든 씬의 경로를 고친다 |
//! | 새 PNG를 넣음 | 엔진이 처음 볼 때 `.meta`(새 UID)를 만든다 |
//! | PNG를 고침 | 핫 리로드: 실행 중인 화면이 바뀐다 |
//!
//! UE 대응: 소프트 오브젝트 경로 + 패키지 GUID + 리다이렉터. 리다이렉터 파일 대신 UID가 그 역할을 한다.
//!
//! 로딩: 헤드리스는 **동기**(결정성: 같은 프레임에 항상 같은 화면), 창 모드는 **백그라운드 스레드**
//! (큰 이미지를 풀어도 프레임이 멈추지 않음). 로딩 중인 스프라이트는 그리지 않는다.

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
    AssetIndex, GRAPH_SUFFIXES, IndexEntry, IndexIssue, PREFAB_SUFFIX, meta_path, relative,
};
pub use meta::{Filter, ImageSettings, META_FORMAT, MetaFile, new_uid};

use crate::watch::Watcher;

// ---------------------------------------------------------------- 참조

/// 씬·컴포넌트에 저장하는 에셋 참조: UID(바뀌지 않음) + 경로(사람·AI가 읽음).
///
/// 씬 파일에서는 `(uid: "img_91be04d2", path: "images/ship.png")`. 손으로 쓸 때는 `uid`를 빼도 된다
/// (`(path: "images/ship.png")`) — 다음 저장 때 채워진다.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct AssetRef {
    /// 바뀌지 않는 ID (없으면 경로로 찾는다)
    pub uid: Option<String>,
    /// 에셋 폴더 기준 경로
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
        // `uid` 칸은 없어도 항상 둔다 (`None`): 기본값 틀(`fill_defaults`)이 씬의 `uid`를
        // "모르는 필드"로 버리지 않게. 저장할 때는 기본값(`None`)과 같으면 `strip_defaults`가 뺀다.
        // UID가 있으면 `Some(..)` 없이 문자열로 쓴다 (손으로 쓰는 형식 `(uid: "img_..", path: ..)`과 같게).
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
        // 옛 형식(경로 문자열만)도 받아 준다: "images/ship.png"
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

// ---------------------------------------------------------------- 서버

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
    jobs: mpsc::Sender<Job>,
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
    /// 이미지가 아닌 에셋(스크립트 등) 중 바뀐 것 — 그 에셋을 쓰는 기능이 [`AssetServer::take_changed`]로 가져간다.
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

    /// 참조를 에셋 번호로 바꾼다: UID 우선, 없으면 경로. 찾지 못하면 `None` (경고는 한 번만).
    ///
    /// 하위 에셋: `uid#이름` / `경로#이름` (예: glTF 안의 이미지 `mdl_1234abcd#image0`)은 바깥 에셋이 있으면
    /// `AssetId::from_uid("<바깥 UID>#이름")`이 된다. 내용은 바깥 에셋을 읽는 쪽이 `Assets`에 넣는다 (UE: 패키지 안의 서브오브젝트).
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

    /// 에셋 파일을 감시 대상에 넣는다 (직접 읽지 않는 에셋 — 예: 다른 기능이 경로로 읽는 프리팹).
    /// 바뀌면 [`AssetServer::take_changed`]로 나온다. 감시가 꺼져 있으면(헤드리스, 원격 제어 없음) 아무것도 하지 않는다.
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

    /// 다시 불러온다 (핫 리로드, `asset.reload`). 이미지는 바로 다시 임포트하고, 그 밖의 에셋(스크립트·glTF·소리 등)은
    /// 바뀐 목록에 넣어 그 에셋을 쓰는 기능이 [`AssetServer::take_changed`]로 가져가게 한다.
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
        match self.mode {
            LoadMode::Sync => {
                let result = image::import(&job.source, &job.cache, job.settings);
                self.finish(id, result, job.settings, images);
            }
            LoadMode::Async => {
                self.states.insert(id, LoadState::Loading);
                let loader = self.loader.get_or_insert_with(start_loader);
                if loader.jobs.send(job).is_err() {
                    self.states
                        .insert(id, LoadState::Failed("로딩 스레드가 멈췄습니다".to_owned()));
                }
            }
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

    /// 에셋 폴더를 다시 색인한다 (파일을 옮기거나 새로 넣었을 때). 불러온 에셋은 UID가 같으면 그대로 쓴다.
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
        tracing::error!(%error, "에셋 로딩 스레드를 시작할 수 없습니다");
    }
    Loader { jobs, done }
}

// ---------------------------------------------------------------- 플러그인

/// 에셋 기능: 색인을 만들고, 프레임마다 로딩 결과·파일 변경을 반영한다. `asset.*` 명령 등록.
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
        // 핫 리로드: 창 모드이거나 원격 제어 중일 때 (CI의 --frames 실행에서는 끔).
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
