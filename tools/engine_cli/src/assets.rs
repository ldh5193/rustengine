//! 에셋 참조 검사·수정과 이름 바꾸기 (`rengine asset check`의 참조 부분, `rengine asset mv`).
//!
//! 씬 파일은 **다시 쓰지 않고 참조 문자열만 바꾼다** — 사람이 적은 주석·줄 배치가 그대로 남는다.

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

/// `(uid: .., path: ..)` 모양의 값이면 참조로 본다.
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
    }
    out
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
        let by_uid = r.uid.as_deref().and_then(|u| index.by_uid(u));
        match (by_uid, index.by_path(&r.path)) {
            (Some(entry), _) if entry.path == r.path => {}
            (Some(entry), _) => issues.push(issue(
                format!(
                    "경로가 바뀜: `{}` → `{}` (UID {}로 찾을 수 있음)",
                    r.path, entry.path, entry.uid
                ),
                Some((
                    format!("uid: \"{}\", path: \"{}\"", entry.uid, r.path),
                    format!("uid: \"{}\", path: \"{}\"", entry.uid, entry.path),
                )),
            )),
            (None, Some(entry)) => match &r.uid {
                None => issues.push(issue(
                    format!("UID가 없음 (경로로 찾음 → {})", entry.uid),
                    Some((
                        format!("(path: \"{}\")", r.path),
                        format!("(uid: \"{}\", path: \"{}\")", entry.uid, r.path),
                    )),
                )),
                Some(bad) => issues.push(issue(
                    format!("UID {bad}가 색인에 없음 (경로로 찾음 → {})", entry.uid),
                    Some((
                        format!("uid: \"{bad}\", path: \"{}\"", r.path),
                        format!("uid: \"{}\", path: \"{}\"", entry.uid, r.path),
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

/// 고칠 수 있는 문제를 파일에 반영한다 (문자열 치환). 고친 개수.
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
            // 같은 참조가 여러 번 나오면 첫 수정이 모두 바꿨다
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

/// 에셋을 옮기고 모든 씬의 참조 경로를 고친다. `from`·`to`는 에셋 폴더 기준.
///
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
    // .meta가 없으면 여기서 만든다 (UID가 있어야 옮긴 뒤에도 찾을 수 있다).
    let index = AssetIndex::scan(root, true).map_err(anyhow::Error::msg)?;
    let uid = index
        .by_path(&from)
        .with_context(|| format!("{from}의 .meta를 읽을 수 없습니다"))?
        .uid
        .clone();
    let pattern = format!("path: \"{from}\"");
    let replacement = format!("path: \"{to}\"");
    let mut updated = Vec::new();
    for scene in scenes {
        let text =
            std::fs::read_to_string(scene).with_context(|| format!("{} 읽기", scene.display()))?;
        let count = text.matches(pattern.as_str()).count();
        if count > 0 {
            if !dry_run {
                std::fs::write(scene, text.replace(pattern.as_str(), &replacement))
                    .with_context(|| format!("{} 쓰기", scene.display()))?;
            }
            updated.push((scene.display().to_string(), count));
        }
    }
    if !dry_run {
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::rename(&source, &target).context("파일 옮기기")?;
        std::fs::rename(meta_path(&source), meta_path(&target)).context(".meta 옮기기")?;
    }
    Ok(MoveReport {
        uid,
        from,
        to,
        updated,
        applied: !dry_run,
    })
}

/// 에셋 폴더 기준 경로로: `assets/images/a.png`, `images\a.png` → `images/a.png`.
fn normalize(root: &Path, path: &str) -> String {
    let path = path.replace('\\', "/");
    let root = root.to_string_lossy().replace('\\', "/");
    let root = root.trim_end_matches('/');
    path.strip_prefix(&format!("{root}/"))
        .unwrap_or(&path)
        .to_owned()
}
