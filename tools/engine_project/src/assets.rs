//! 에셋 참조 검사·수정과 이름 바꾸기 (`asset check`의 참조 부분, `asset mv`). 씬은 참조 문자열만 바꾼다.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use engine_asset::{AssetIndex, meta_path};
use engine_reflect::Value;
use engine_scene::SceneDoc;
use serde::Serialize;

/// 씬 안에서 찾은 에셋 참조 하나.
#[derive(Debug, Clone, Serialize)]
pub struct FoundRef {
    /// 엔티티 키.
    pub entity: String,
    /// 컴포넌트 안의 위치 (`Sprite.image`).
    pub at: String,
    /// 적힌 UID.
    pub uid: Option<String>,
    /// 적힌 경로.
    pub path: String,
}

/// 참조 문제와 고치는 방법.
#[derive(Debug, Clone, Serialize)]
pub struct RefIssue {
    /// 파일.
    pub file: String,
    /// 엔티티 키와 위치.
    pub at: String,
    /// 원인.
    pub message: String,
    /// `--fix`로 고칠 수 있으면 (바꿀 문자열, 새 문자열).
    #[serde(skip)]
    pub fix: Option<(String, String)>,
    /// 고쳤는지.
    pub fixed: bool,
}

fn as_ref(value: &Value) -> Option<(Option<String>, String)> {
    let fields = match value {
        Value::Struct(fields) => fields,
        Value::Enum { variant, data } if variant == "Asset" => match data.as_ref() {
            Value::Struct(fields) => fields,
            _ => return None,
        },
        _ => return None,
    };
    if fields.iter().any(|(k, _)| k != "uid" && k != "path") {
        return None;
    }
    let path = fields
        .iter()
        .find(|(k, _)| k == "path")?
        .1
        .as_str()?
        .to_owned();
    let uid = fields
        .iter()
        .find(|(k, _)| k == "uid")
        .and_then(|(_, v)| match v {
            Value::String(s) => Some(s.clone()),
            Value::Option(Some(inner)) => inner.as_str().map(str::to_owned),
            _ => None,
        });
    Some((uid, path))
}

fn walk(value: &Value, at: &str, entity: &str, out: &mut Vec<FoundRef>) {
    if let Some((uid, path)) = as_ref(value) {
        out.push(FoundRef {
            entity: entity.to_owned(),
            at: at.to_owned(),
            uid,
            path,
        });
        return;
    }
    let join = |k: &str| {
        if at.is_empty() {
            k.to_owned()
        } else {
            format!("{at}.{k}")
        }
    };
    match value {
        Value::Struct(fields) => {
            for (k, v) in fields {
                walk(v, &join(k), entity, out);
            }
        }
        Value::List(items) | Value::Tuple(items) => {
            for (i, v) in items.iter().enumerate() {
                walk(v, &join(&i.to_string()), entity, out);
            }
        }
        Value::Option(Some(inner)) => walk(inner, at, entity, out),
        Value::Enum { data, .. } => walk(data, at, entity, out),
        _ => {}
    }
}

/// 씬 문서의 모든 에셋 참조.
#[must_use]
pub fn find_refs(doc: &SceneDoc) -> Vec<FoundRef> {
    let mut out = Vec::new();
    for entity in &doc.entities {
        for (component, value) in &entity.components {
            walk(value, component, &entity.key, &mut out);
        }
        if let Some(prefab) = &entity.prefab {
            out.push(FoundRef {
                entity: entity.key.clone(),
                at: "prefab.source".to_owned(),
                uid: prefab.source.uid.clone(),
                path: prefab.source.path.clone(),
            });
            for (local, o) in &prefab.overrides {
                for (component, value) in &o.components {
                    let at = format!("prefab.overrides.{local}.{component}");
                    walk(value, &at, &entity.key, &mut out);
                }
            }
        }
    }
    out
}

/// 엔진 없이 프리팹을 읽는 로더: UID로 먼저(색인), 없으면 경로로 에셋 폴더에서.
pub fn prefab_loader<'a>(
    root: &'a Path,
    index: Option<&'a AssetIndex>,
) -> impl FnMut(&engine_scene::PrefabRef) -> Result<String, String> + 'a {
    move |source| {
        let path = source
            .uid
            .as_deref()
            .and_then(|uid| index.and_then(|i| i.by_uid(uid)))
            .map_or(source.path.as_str(), |entry| entry.path.as_str());
        std::fs::read_to_string(root.join(path)).map_err(|e| format!("{path}: {e}"))
    }
}

fn split_sub(text: &str) -> (&str, &str) {
    text.find('#').map_or((text, ""), |i| text.split_at(i))
}

/// 참조를 색인과 맞춰 본다.
#[must_use]
pub fn check_refs(file: &str, doc: &SceneDoc, index: &AssetIndex) -> Vec<RefIssue> {
    let mut issues = Vec::new();
    for r in find_refs(doc) {
        let at = format!("{}  {}", r.entity, r.at);
        let issue = |message: String, fix: Option<(String, String)>| RefIssue {
            file: file.to_owned(),
            at: at.clone(),
            message,
            fix,
            fixed: false,
        };
        let (outer_path, sub) = split_sub(&r.path);
        let by_uid = r.uid.as_deref().and_then(|u| index.by_uid(split_sub(u).0));
        match (by_uid, index.by_path(outer_path)) {
            (Some(entry), _) if entry.path == outer_path => {}
            (Some(entry), _) => {
                let uid = r.uid.as_deref().unwrap_or_default();
                issues.push(issue(
                    format!(
                        "경로가 바뀜: `{}` → `{}{sub}` (UID {}로 찾을 수 있음)",
                        r.path, entry.path, entry.uid
                    ),
                    Some((
                        format!("uid: \"{uid}\", path: \"{}\"", r.path),
                        format!("uid: \"{uid}\", path: \"{}{sub}\"", entry.path),
                    )),
                ));
            }
            (None, Some(entry)) => match &r.uid {
                None => issues.push(issue(
                    format!("UID가 없음 (경로로 찾음 → {}{sub})", entry.uid),
                    Some((
                        format!("(path: \"{}\")", r.path),
                        format!("(uid: \"{}{sub}\", path: \"{}\")", entry.uid, r.path),
                    )),
                )),
                Some(bad) => issues.push(issue(
                    format!("UID {bad}가 색인에 없음 (경로로 찾음 → {}{sub})", entry.uid),
                    Some((
                        format!("uid: \"{bad}\", path: \"{}\"", r.path),
                        format!("uid: \"{}{sub}\", path: \"{}\"", entry.uid, r.path),
                    )),
                )),
            },
            (None, None) => issues.push(issue(
                format!(
                    "깨진 참조: UID {}도 경로 `{}`도 없음",
                    r.uid.as_deref().unwrap_or("(없음)"),
                    r.path
                ),
                None,
            )),
        }
    }
    issues
}

/// 고칠 수 있는 문제를 파일에 반영하고 고친 개수를 돌려준다.
///
/// # Errors
/// 파일을 읽거나 쓸 수 없으면.
pub fn apply_fixes(file: &Path, issues: &mut [RefIssue]) -> Result<usize> {
    let mut text =
        std::fs::read_to_string(file).with_context(|| format!("{} 읽기", file.display()))?;
    let mut fixed = 0;
    for issue in issues.iter_mut() {
        let Some((from, to)) = &issue.fix else {
            continue;
        };
        if text.contains(from.as_str()) {
            text = text.replace(from.as_str(), to);
            issue.fixed = true;
            fixed += 1;
        } else if text.contains(to.as_str()) {
            issue.fixed = true;
        }
    }
    if fixed > 0 {
        std::fs::write(file, text).with_context(|| format!("{} 쓰기", file.display()))?;
    }
    Ok(fixed)
}

/// `mv` 결과.
#[derive(Debug, Serialize)]
pub struct MoveReport {
    /// 옮긴 에셋의 UID.
    pub uid: String,
    /// 옮기기 전 경로.
    pub from: String,
    /// 옮긴 뒤 경로.
    pub to: String,
    /// (씬 파일, 바꾼 참조 수).
    pub updated: Vec<(String, usize)>,
    /// 실제로 바꿨는지 (`--dry-run`이면 false).
    pub applied: bool,
}

/// 에셋 참조를 담을 수 있는 파일들 (씬·프리팹·시트·파티클, 경로순).
///
/// # Errors
/// 폴더를 읽을 수 없으면.
pub fn reference_files(root: &Path) -> Result<Vec<PathBuf>> {
    const SUFFIXES: [&str; 4] = [
        ".scene.ron",
        engine_scene::prefab::PREFAB_SUFFIX,
        engine_asset::SHEET_SUFFIX,
        engine_asset::PARTICLE_SUFFIX,
    ];
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
        let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
            .with_context(|| format!("{} 읽기 실패", dir.display()))?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .collect();
        entries.sort();
        for path in entries {
            if path.is_dir() {
                walk(&path, out)?;
            } else if SUFFIXES.iter().any(|s| path.to_string_lossy().ends_with(s)) {
                out.push(path);
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(root, &mut out)?;
    Ok(out)
}

/// 이 에셋 경로를 가리키는 참조 수 (씬·프리팹 전체).
#[must_use]
pub fn count_refs(root: &Path, path: &str) -> usize {
    reference_files(root)
        .unwrap_or_default()
        .iter()
        .filter_map(|file| std::fs::read_to_string(file).ok())
        .filter_map(|text| SceneDoc::parse(&text).ok())
        .map(|doc| {
            find_refs(&doc)
                .iter()
                .filter(|r| split_sub(&r.path).0 == path)
                .count()
        })
        .sum()
}

/// 에셋과 `.meta`를 옮기고 모든 씬의 참조 경로(하위 에셋 포함)를 고친다.
/// # Errors
/// 원본이 없거나, 대상이 이미 있거나, 파일을 옮길 수 없으면.
pub fn move_asset(
    root: &Path,
    from: &str,
    to: &str,
    scenes: &[PathBuf],
    dry_run: bool,
) -> Result<MoveReport> {
    let (from, to) = (normalize(root, from), normalize(root, to));
    let source = root.join(&from);
    let target = root.join(&to);
    if !source.is_file() {
        bail!("{}이(가) 없습니다", source.display());
    }
    if target.exists() {
        bail!("{}이(가) 이미 있습니다", target.display());
    }
    if meta_path(&target).exists() {
        bail!("{}이(가) 이미 있습니다", meta_path(&target).display());
    }
    let index = AssetIndex::scan(root, !dry_run).map_err(anyhow::Error::msg)?;
    let uid = match index.by_path(&from) {
        Some(entry) => entry.uid.clone(),
        None if dry_run && !meta_path(&source).exists() => {
            "(.meta 없음 — 실제로 옮길 때 만든다)".to_owned()
        }
        None => bail!("{from}의 .meta를 읽을 수 없습니다"),
    };
    let patterns = [
        (format!("path: \"{from}\""), format!("path: \"{to}\"")),
        (format!("path: \"{from}#"), format!("path: \"{to}#")),
    ];
    let mut rewrites = Vec::new();
    for scene in scenes {
        let text =
            std::fs::read_to_string(scene).with_context(|| format!("{} 읽기", scene.display()))?;
        let count: usize = patterns
            .iter()
            .map(|(p, _)| text.matches(p.as_str()).count())
            .sum();
        if count > 0 {
            let new_text = patterns
                .iter()
                .fold(text, |t, (p, r)| t.replace(p.as_str(), r));
            rewrites.push((scene, new_text, count));
        }
    }
    if !dry_run {
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).context("대상 폴더 만들기")?;
        }
        std::fs::rename(&source, &target).context("파일 옮기기")?;
        if let Err(error) = std::fs::rename(meta_path(&source), meta_path(&target)) {
            let rollback = std::fs::rename(&target, &source);
            return Err(anyhow::Error::new(error)).context(match rollback {
                Ok(()) => ".meta 옮기기 (에셋은 원래 자리로 되돌림)".to_owned(),
                Err(e) => format!(".meta 옮기기 (에셋을 되돌리지도 못함: {e})"),
            });
        }
        for (scene, text, _) in &rewrites {
            std::fs::write(scene, text).with_context(|| format!("{} 쓰기", scene.display()))?;
        }
    }
    Ok(MoveReport {
        uid,
        from,
        to,
        updated: rewrites
            .into_iter()
            .map(|(scene, _, count)| (scene.display().to_string(), count))
            .collect(),
        applied: !dry_run,
    })
}

fn normalize(root: &Path, path: &str) -> String {
    let path = path.replace('\\', "/");
    let root = root.to_string_lossy().replace('\\', "/");
    let root = root.trim_end_matches('/');
    path.strip_prefix(&format!("{root}/"))
        .unwrap_or(&path)
        .to_owned()
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use engine_asset::{AssetIndex, meta_path};
    use engine_scene::SceneDoc;

    use super::{check_refs, move_asset};

    fn temp_root(name: &str) -> PathBuf {
        let root = std::env::temp_dir()
            .join(format!("rengine-assets-{name}-{}", std::process::id()))
            .join("assets");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    const MODEL_META: &str = "(format: 1, uid: \"mdl_00000001\", importer: \"gltf\")";

    fn scene(path: &str, uid: &str) -> String {
        format!(
            "(\n    format: 1,\n    entities: {{\n        \"lamp\": (\n            components: {{\n                \"Mat\": (image: (uid: \"{uid}\", path: \"{path}\")),\n            }},\n        ),\n    }},\n)\n"
        )
    }

    #[test]
    fn sub_asset_refs_are_checked_against_outer_asset() {
        let root = temp_root("subcheck");
        write(&root.join("models/a.gltf"), "{}");
        write(&meta_path(&root.join("models/a.gltf")), MODEL_META);
        let index = AssetIndex::scan(&root, false).unwrap();

        let ok = SceneDoc::parse(&scene("models/a.gltf#image0", "mdl_00000001#image0")).unwrap();
        let issues = check_refs("s", &ok, &index);
        assert!(
            issues.is_empty(),
            "{:?}",
            issues.iter().map(|i| &i.message).collect::<Vec<_>>()
        );

        let moved =
            SceneDoc::parse(&scene("models/old.gltf#image0", "mdl_00000001#image0")).unwrap();
        let issues = check_refs("s", &moved, &index);
        assert_eq!(issues.len(), 1);
        assert_eq!(
            issues[0].fix.as_ref().unwrap().1,
            "uid: \"mdl_00000001#image0\", path: \"models/a.gltf#image0\""
        );

        let broken =
            SceneDoc::parse(&scene("models/nope.gltf#image0", "mdl_ffffffff#image0")).unwrap();
        assert!(
            check_refs("s", &broken, &index)[0]
                .message
                .contains("깨진 참조")
        );
    }

    #[test]
    fn mv_rewrites_sub_asset_paths() {
        let root = temp_root("mvsub");
        write(&root.join("models/a.gltf"), "{}");
        write(&meta_path(&root.join("models/a.gltf")), MODEL_META);
        let scene_file = root.join("scenes/s.scene.ron");
        let text = format!(
            "{}// (path: \"models/a.gltf\")\n",
            scene("models/a.gltf#image0", "mdl_00000001#image0")
        );
        write(&scene_file, &text);
        let report = move_asset(
            &root,
            "models/a.gltf",
            "models/b.gltf",
            std::slice::from_ref(&scene_file),
            false,
        )
        .unwrap();
        assert_eq!(report.updated[0].1, 2);
        let after = std::fs::read_to_string(&scene_file).unwrap();
        assert!(after.contains("path: \"models/b.gltf#image0\""), "{after}");
        assert!(after.contains("(path: \"models/b.gltf\")"), "{after}");
        assert!(root.join("models/b.gltf").is_file());
        assert!(meta_path(&root.join("models/b.gltf")).is_file());
    }

    #[test]
    fn mv_failure_leaves_scenes_untouched() {
        let root = temp_root("mvfail");
        write(&root.join("a.png"), "png");
        write(
            &meta_path(&root.join("a.png")),
            "(format: 1, uid: \"img_00000001\")",
        );
        write(&root.join("blocker"), "");
        let scene_file = root.join("s.scene.ron");
        let text = scene("a.png", "img_00000001");
        write(&scene_file, &text);
        let result = move_asset(
            &root,
            "a.png",
            "blocker/a.png",
            std::slice::from_ref(&scene_file),
            false,
        );
        assert!(result.is_err());
        assert_eq!(
            std::fs::read_to_string(&scene_file).unwrap(),
            text,
            "씬은 그대로"
        );
        assert!(root.join("a.png").is_file());
        assert!(meta_path(&root.join("a.png")).is_file());
    }

    #[test]
    fn mv_unreadable_meta_touches_nothing() {
        let root = temp_root("mvmeta");
        write(&root.join("a.png"), "png");
        std::fs::create_dir_all(meta_path(&root.join("a.png"))).unwrap();
        let scene_file = root.join("s.scene.ron");
        let text = scene("a.png", "img_00000001");
        write(&scene_file, &text);
        assert!(
            move_asset(
                &root,
                "a.png",
                "b.png",
                std::slice::from_ref(&scene_file),
                false
            )
            .is_err()
        );
        assert!(root.join("a.png").is_file(), "에셋은 원래 자리");
        assert!(!root.join("b.png").exists());
        assert_eq!(std::fs::read_to_string(&scene_file).unwrap(), text);
    }

    #[test]
    fn mv_dry_run_writes_nothing() {
        let root = temp_root("mvdry");
        write(&root.join("a.png"), "png");
        write(&root.join("other.png"), "png");
        let scene_file = root.join("s.scene.ron");
        let text = scene("a.png", "img_00000001");
        write(&scene_file, &text);
        let report = move_asset(
            &root,
            "a.png",
            "b.png",
            std::slice::from_ref(&scene_file),
            true,
        )
        .unwrap();
        assert!(!report.applied);
        assert_eq!(report.updated[0].1, 1);
        assert!(
            !meta_path(&root.join("a.png")).exists(),
            ".meta를 만들지 않는다"
        );
        assert!(!meta_path(&root.join("other.png")).exists());
        assert_eq!(std::fs::read_to_string(&scene_file).unwrap(), text);
        assert!(root.join("a.png").is_file());
    }
}
