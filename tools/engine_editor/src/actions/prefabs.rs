//! 프리팹 동작: 프리팹 파일 읽어 두기, 엔티티를 프리팹으로 만들기, 인스턴스 풀기.

use std::path::Path;

use engine_ecs::World;
use engine_scene::prefab::{self, PrefabRef, PrefabUse};
use engine_scene::{PrefabLoader, SceneDoc, SceneEntityDoc};

use super::common::{display_name, edit, log, slug};
use crate::doc::{EditOp, EditorDoc};
use crate::project::{self, Project};
use crate::{EditorState, preview};

/// 문서의 인스턴스들이 가리키는 프리팹.
fn prefab_refs(doc: &SceneDoc) -> Vec<PrefabRef> {
    doc.entities
        .iter()
        .filter_map(|e| e.prefab.as_ref().map(|p| p.source.clone()))
        .collect()
}

/// 문서가 가리키는 프리팹 파일(안쪽 프리팹까지)을 읽어 두고 펼친 모양을 다시 만든다. `force`면 다시 읽는다.
pub fn load_prefabs(world: &mut World, force: bool) {
    let Some(mut doc) = world.remove_resource::<EditorDoc>() else {
        return;
    };
    if force {
        doc.prefab_texts.clear();
    }
    if let Some(server) = world.resource::<engine_asset::AssetServer>() {
        doc.prefab_uids = server
            .index()
            .iter()
            .filter(|e| e.importer == "prefab")
            .map(|e| (e.uid.clone(), e.path.clone()))
            .collect();
    }
    let loader = world.resource::<PrefabLoader>().map(|l| l.0);
    let mut queue = prefab_refs(&doc.scene);
    let mut read_count = 0;
    while let (Some(source), Some(load)) = (queue.pop(), loader) {
        let path = source
            .uid
            .as_ref()
            .and_then(|u| doc.prefab_uids.get(u))
            .cloned()
            .unwrap_or_else(|| source.path.clone());
        if doc.prefab_texts.contains_key(&path) || read_count > 256 {
            continue;
        }
        read_count += 1;
        if let Ok(text) = load(world, &source) {
            if let Ok(inner) = SceneDoc::parse(&text) {
                queue.extend(prefab_refs(&inner));
            }
            doc.prefab_texts.insert(path, text);
        }
    }
    let had = doc.view_error.clone();
    doc.rebuild_view();
    let error = doc.view_error.clone();
    world.insert_resource(doc);
    if let (Some(e), Some(state)) = (error, world.resource_mut::<EditorState>())
        && had.as_ref() != Some(&e)
    {
        state.log(format!("프리팹 펼치기 실패: {e}"));
    }
}

/// 문서가 바뀌었거나 펼치기에 실패했으면 프리팹을 다시 읽어 펼친다.
pub(super) fn ensure_prefabs(world: &mut World) {
    let missing = world.resource::<EditorDoc>().is_some_and(|d| {
        d.view_revision != Some(d.revision) || (d.view_error.is_some() && d.scene.has_prefabs())
    });
    if missing {
        load_prefabs(world, false);
    }
}

/// 에셋 색인과 프리팹 파일을 다시 읽고 미리 보기를 다시 만든다.
pub(super) fn reload_prefabs(world: &mut World) {
    if let Some(server) = world.resource_mut::<engine_asset::AssetServer>() {
        server.rescan();
    }
    load_prefabs(world, true);
    preview::rebuild(world);
    if let Some(s) = world.resource_mut::<EditorState>() {
        s.log("프리팹을 다시 읽었습니다");
    }
}

/// 새 프리팹 파일 경로: `prefabs/<이름>.prefab.ron` (겹치면 `_2`..).
fn new_prefab_path(assets: &Path, stem: &str) -> String {
    let free = |p: &str| !engine_platform::fs::exists(&assets.join(p));
    let first = format!("prefabs/{stem}{}", prefab::PREFAB_SUFFIX);
    if free(&first) {
        return first;
    }
    (2..10_000)
        .map(|n| format!("prefabs/{stem}_{n}{}", prefab::PREFAB_SUFFIX))
        .find(|p| free(p))
        .unwrap_or(first)
}

/// 엔티티(자손 포함)를 프리팹 파일로 쓰고 그 자리를 인스턴스로 바꾼다.
pub(super) fn make_prefab(world: &mut World, key: &str, path: Option<String>) {
    let assets = world
        .resource::<Project>()
        .map_or_default(|p| p.assets.clone());
    let Some(doc) = world.resource::<EditorDoc>() else {
        return;
    };
    let Some(root) = doc.raw_entity(key).cloned() else {
        let why = if doc.is_part(key) {
            "프리팹 안 엔티티입니다"
        } else {
            "엔티티가 없습니다"
        };
        log(world, format!("프리팹으로 만들기 실패: `{key}` {why}"));
        return;
    };
    let stem = slug(&display_name(&root));
    let path = path.unwrap_or_else(|| new_prefab_path(&assets, &stem));
    if !path.ends_with(prefab::PREFAB_SUFFIX) {
        log(
            world,
            format!(
                "프리팹 경로는 `{}`로 끝나야 합니다: {path}",
                prefab::PREFAB_SUFFIX
            ),
        );
        return;
    }
    let target = assets.join(&path);
    if engine_platform::fs::exists(&target) {
        log(world, format!("{path}가 이미 있습니다"));
        return;
    }
    let text = prefab_text(doc, key, &stem);
    if let Err(e) = engine_platform::fs::write_output_file(&target, text.as_bytes()) {
        log(world, format!("프리팹 쓰기 실패 {}: {e}", target.display()));
        return;
    }
    let uid = world
        .resource_mut::<engine_asset::AssetServer>()
        .and_then(|server| {
            server.rescan();
            server.index().by_path(&path).map(|e| e.uid.clone())
        });
    replace_with_instance(world, &root, &path, text, uid);
}

/// 프리팹 파일 내용: 엔티티와 자손의 키를 프리팹 이름 아래로 바꾼 문서.
fn prefab_text(doc: &EditorDoc, key: &str, stem: &str) -> String {
    let rename = |k: &str| match k.strip_prefix(key).and_then(|r| r.strip_prefix('/')) {
        _ if k == key => stem.to_owned(),
        Some(rest) => format!("{stem}/{rest}"),
        None => format!("{stem}/{k}"),
    };
    let mut keys = Vec::new();
    collect_raw_subtree(doc, key, &mut keys);
    let entities: Vec<SceneEntityDoc> = keys
        .iter()
        .filter_map(|k| doc.raw_entity(k))
        .map(|e| SceneEntityDoc {
            key: rename(&e.key),
            parent: if e.key == key {
                None
            } else {
                e.parent.as_deref().map(rename)
            },
            components: e.components.clone(),
            prefab: e.prefab.clone(),
        })
        .collect();
    format!(
        "// 프리팹: 에디터에서 `{key}`로 만듦. 배치(인스턴스)는 바꾼 필드만 덮어쓴다.\n{}",
        SceneDoc { entities }.to_ron()
    )
}

/// 문서에서 엔티티와 자손을 빼고 같은 키의 프리팹 인스턴스를 넣는다.
fn replace_with_instance(
    world: &mut World,
    root: &SceneEntityDoc,
    path: &str,
    text: String,
    uid: Option<String>,
) {
    let key = root.key.as_str();
    let Some(doc) = world.resource_mut::<EditorDoc>() else {
        return;
    };
    doc.prefab_texts.insert(path.to_owned(), text);
    if let Some(uid) = &uid {
        doc.prefab_uids.insert(uid.clone(), path.to_owned());
    }
    let index = doc.index_of(key).unwrap_or(doc.scene.entities.len());
    let instance = SceneEntityDoc {
        key: key.to_owned(),
        parent: root.parent.clone(),
        components: Vec::new(),
        prefab: Some(PrefabUse::new(PrefabRef {
            uid,
            path: path.to_owned(),
        })),
    };
    let EditOp::Batch(mut ops) = doc.remove_subtree(key) else {
        return;
    };
    ops.push(EditOp::InsertEntity {
        index,
        entity: instance,
    });
    edit(
        world,
        &format!("`{key}` → 프리팹 {path}"),
        EditOp::Batch(ops),
    );
    log(
        world,
        format!("프리팹 만듦: {path} (Undo는 씬만 되돌린다 — 파일은 남음)"),
    );
    project::scan_scenes(world);
}

/// 파일 문서의 엔티티와 자손 키 (프리팹 안 엔티티를 부모로 둔 것 포함), 부모가 먼저.
fn collect_raw_subtree(doc: &EditorDoc, key: &str, out: &mut Vec<String>) {
    if out.iter().any(|k| k == key) || out.len() > 100_000 {
        return;
    }
    if doc.raw_entity(key).is_some() {
        out.push(key.to_owned());
    }
    for child in doc.children(key) {
        collect_raw_subtree(doc, &child, out);
    }
}

/// 프리팹 인스턴스를 펼친 모양 그대로 보통 엔티티들로 바꾼다.
pub(super) fn unpack_prefab(world: &mut World, key: &str) {
    let Some(doc) = world.resource::<EditorDoc>() else {
        return;
    };
    let Some(raw) = doc.raw_entity(key).filter(|e| e.prefab.is_some()).cloned() else {
        log(world, format!("`{key}`는 프리팹 인스턴스가 아닙니다"));
        return;
    };
    let Some(index) = doc.index_of(key) else {
        return;
    };
    let parts: Vec<SceneEntityDoc> = doc
        .view
        .doc
        .entities
        .iter()
        .zip(&doc.view.links)
        .filter(|(_, l)| l.as_ref().is_some_and(|l| l.instance == key))
        .map(|(e, _)| e.clone())
        .collect();
    let Some(root) = parts.iter().find(|e| e.key == key).cloned() else {
        log(
            world,
            format!("`{key}`를 펼칠 수 없습니다 (프리팹 파일 확인)"),
        );
        return;
    };
    let mut ops = vec![EditOp::ReplaceEntity {
        entity: SceneEntityDoc {
            parent: raw.parent.clone(),
            prefab: None,
            ..root
        },
    }];
    for (i, part) in parts.into_iter().filter(|e| e.key != key).enumerate() {
        ops.push(EditOp::InsertEntity {
            index: index + 1 + i,
            entity: part,
        });
    }
    edit(world, &format!("`{key}` 프리팹 풀기"), EditOp::Batch(ops));
}
