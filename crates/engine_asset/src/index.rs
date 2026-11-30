//! 에셋 색인: 에셋 폴더를 훑어 UID ↔ 경로 표를 만든다. 엔진과 `rengine`이 같은 코드를 쓴다.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use crate::meta::{ImageSettings, MetaFile};

/// `.meta`가 필요한(임포터가 있는) 소스 확장자.
const SOURCE_EXTENSIONS: &[&str] = &["png", "luau", "gltf", "glb", "wav", "ogg"];

/// 도메인 그래프 파일 이름 끝 (M10, `engine_graph`). 임포터 `graph`, UID 접두사 `gph_`.
pub const GRAPH_SUFFIXES: &[&str] = &[".bt.ron"];

/// 프리팹 파일 이름 끝 (M15, `engine_scene::prefab::PREFAB_SUFFIX`와 같음). 임포터 `prefab`, UID 접두사 `pfb_`.
pub const PREFAB_SUFFIX: &str = ".prefab.ron";

/// 색인 항목 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexEntry {
    /// UID.
    pub uid: String,
    /// 에셋 폴더 기준 경로 (`/` 구분).
    pub path: String,
    /// 임포터 이름.
    pub importer: String,
    /// 이미지 설정.
    pub settings: ImageSettings,
}

/// 색인 중 발견한 문제.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexIssue {
    /// 관련 파일 (에셋 폴더 기준).
    pub path: String,
    /// 원인.
    pub message: String,
}

/// UID ↔ 경로 색인.
#[derive(Debug, Clone, Default)]
pub struct AssetIndex {
    by_uid: BTreeMap<String, IndexEntry>,
    by_path: HashMap<String, String>,
    /// 색인을 만들며 발견한 문제 (깨진 `.meta`, 중복 UID, 원본 없는 `.meta`).
    pub issues: Vec<IndexIssue>,
    /// 이번에 새로 만들었거나 새 uid를 넣어 고쳐 쓴 `.meta` (경로).
    pub created: Vec<String>,
}

/// `root` 기준 상대 경로를 `/`로 이은 문자열로.
#[must_use]
pub fn relative(root: &Path, path: &Path) -> String {
    let rel = path.strip_prefix(root).unwrap_or(path);
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

fn is_source(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    if GRAPH_SUFFIXES.iter().any(|s| name.ends_with(s)) || name.ends_with(PREFAB_SUFFIX) {
        return true;
    }
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| SOURCE_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

/// `.meta` 경로 (`ship.png` → `ship.png.meta`).
#[must_use]
pub fn meta_path(source: &Path) -> PathBuf {
    let mut name = source.as_os_str().to_owned();
    name.push(".meta");
    PathBuf::from(name)
}

impl AssetIndex {
    /// `root`(에셋 폴더)를 훑는다. `create_missing`이면 `.meta`가 없는 소스에 새 UID로 만들어 준다
    /// (유니티가 에셋을 처음 볼 때 `.meta`를 만드는 것과 같다).
    ///
    /// # Errors
    /// 폴더를 읽을 수 없으면 I/O 에러 메시지.
    pub fn scan(root: &Path, create_missing: bool) -> Result<Self, String> {
        let files = engine_platform::fs::list_files(root)
            .map_err(|e| format!("{}: {e}", root.display()))?;
        let mut index = Self::default();
        for file in &files {
            let rel = relative(root, file);
            if let Some(source) = rel.strip_suffix(".meta") {
                if !root.join(source).is_file() {
                    index.issue(
                        &rel,
                        "원본 파일이 없는 .meta (원본을 옮기거나 지웠다면 .meta도 함께)",
                    );
                }
                continue;
            }
            if !is_source(file) {
                continue;
            }
            let meta_file = meta_path(file);
            let meta = if engine_platform::fs::exists(&meta_file) {
                // `create_missing`이면 uid가 빠진 .meta(중복을 풀려고 지운 경우)에 새 uid를 주고 설정은 유지해 다시 쓴다.
                let parsed = engine_platform::fs::read_text(&meta_file)
                    .map_err(|e| e.to_string())
                    .and_then(|t| {
                        if create_missing {
                            MetaFile::parse_or_new_uid(&t, &rel)
                        } else {
                            MetaFile::parse(&t).map(|m| (m, false))
                        }
                    });
                match parsed {
                    Ok((meta, false)) => meta,
                    Ok((meta, true)) => {
                        if let Err(error) = engine_platform::fs::write_output_file(
                            &meta_file,
                            meta.to_text().as_bytes(),
                        ) {
                            index.issue(&rel, &format!(".meta를 고쳐 쓸 수 없습니다: {error}"));
                            continue;
                        }
                        index.created.push(format!("{rel}.meta"));
                        meta
                    }
                    Err(error) => {
                        index.issue(&format!("{rel}.meta"), &error);
                        continue;
                    }
                }
            } else if create_missing {
                let meta = MetaFile::new_for(&rel);
                if let Err(error) =
                    engine_platform::fs::write_output_file(&meta_file, meta.to_text().as_bytes())
                {
                    index.issue(&rel, &format!(".meta를 만들 수 없습니다: {error}"));
                    continue;
                }
                index.created.push(format!("{rel}.meta"));
                meta
            } else {
                index.issue(
                    &rel,
                    ".meta가 없습니다 (엔진을 한 번 실행하면 만들어집니다)",
                );
                continue;
            };
            index.add(meta, rel);
        }
        Ok(index)
    }

    fn issue(&mut self, path: &str, message: &str) {
        self.issues.push(IndexIssue {
            path: path.to_owned(),
            message: message.to_owned(),
        });
    }

    fn add(&mut self, meta: MetaFile, path: String) {
        if let Some(existing) = self.by_uid.get(&meta.uid) {
            let message = format!(
                "UID {}가 {}와 겹칩니다 (.meta를 복사했다면 한쪽 uid를 지우세요 — 다음 실행 때 새 uid가 만들어집니다)",
                meta.uid, existing.path
            );
            self.issue(&path, &message);
            return;
        }
        self.by_path.insert(path.clone(), meta.uid.clone());
        self.by_uid.insert(
            meta.uid.clone(),
            IndexEntry {
                uid: meta.uid,
                path,
                importer: meta.importer,
                settings: meta.settings,
            },
        );
    }

    /// UID로 찾는다.
    #[must_use]
    pub fn by_uid(&self, uid: &str) -> Option<&IndexEntry> {
        self.by_uid.get(uid)
    }

    /// 경로로 찾는다.
    #[must_use]
    pub fn by_path(&self, path: &str) -> Option<&IndexEntry> {
        self.by_path.get(path).and_then(|uid| self.by_uid.get(uid))
    }

    /// 경로를 바꾼다 (파일이 옮겨졌을 때).
    pub fn rename(&mut self, uid: &str, new_path: &str) {
        if let Some(entry) = self.by_uid.get_mut(uid) {
            self.by_path.remove(&entry.path);
            new_path.clone_into(&mut entry.path);
            self.by_path.insert(new_path.to_owned(), uid.to_owned());
        }
    }

    /// UID순으로 순회.
    pub fn iter(&self) -> impl Iterator<Item = &IndexEntry> {
        self.by_uid.values()
    }

    /// 항목 수.
    #[must_use]
    pub fn len(&self) -> usize {
        self.by_uid.len()
    }

    /// 비었는지.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.by_uid.is_empty()
    }
}
