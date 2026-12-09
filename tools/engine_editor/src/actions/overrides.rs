//! 프리팹 덮어쓰기 동작: 프리팹 값으로 되돌리기, 프리팹 파일에 적용.

use engine_ecs::World;
use engine_scene::{SceneDoc, prefab};

use super::common::{edit, log};
use crate::doc::{EditOp, EditorDoc};
use crate::preview;
use crate::project::Project;

/// 덮어쓰기를 지워 프리팹 값으로 되돌린다.
pub(super) fn revert_override(world: &mut World, key: &str, component: Option<String>) {
    let Some(doc) = world.resource::<EditorDoc>() else {
        return;
    };
    let Some(link) = doc.link(key).cloned() else {
        log(world, format!("`{key}`는 프리팹에서 온 엔티티가 아닙니다"));
        return;
    };
    let names = match component {
        // 하나를 지정하면 덮어썼는지 묻지 않고 지운다 (뺀 컴포넌트 되살리기 포함).
        Some(name) => vec![name],
        None => overridden_names(doc, key, None),
    };
    if names.is_empty() {
        log(world, format!("`{key}`에 되돌릴 덮어쓰기가 없습니다"));
        return;
    }
    let ops = names
        .iter()
        .map(|name| EditOp::SetPrefabOverride {
            instance: link.instance.clone(),
            local: link.local.clone(),
            name: name.clone(),
            value: None,
            removed: false,
        })
        .collect();
    edit(
        world,
        &format!("{key} 프리팹 값으로 ({})", names.join(", ")),
        EditOp::Batch(ops),
    );
}

/// 덮어쓴 컴포넌트 이름 (`component`가 있으면 그것만, 덮어썼는지 확인).
fn overridden_names(doc: &EditorDoc, key: &str, component: Option<String>) -> Vec<String> {
    let mut names: Vec<String> = component.map_or_else(
        || {
            let mut names: Vec<String> = doc
                .entity(key)
                .map_or_default(|e| e.components.iter().map(|(n, _)| n.clone()).collect());
            names.extend(doc.removed_components(key));
            names
        },
        |name| vec![name],
    );
    names.retain(|n| doc.is_overridden(key, n));
    names
}

/// 프리팹에 적용: 프리팹 파일의 그 엔티티 컴포넌트를 지금 보이는 값으로 바꿔 쓰고 인스턴스 덮어쓰기를 지운다.
/// Undo는 덮어쓰기만 되살리고 프리팹 파일은 되돌리지 않는다.
pub(super) fn apply_override(world: &mut World, key: &str, component: Option<String>) {
    let assets = world
        .resource::<Project>()
        .map_or_default(|p| p.assets.clone());
    let Some(doc) = world.resource::<EditorDoc>() else {
        return;
    };
    let Some(link) = doc.link(key).cloned() else {
        log(world, format!("`{key}`는 프리팹에서 온 엔티티가 아닙니다"));
        return;
    };
    let names = overridden_names(doc, key, component);
    if names.is_empty() {
        log(world, format!("`{key}`에 적용할 덮어쓰기가 없습니다"));
        return;
    }
    let Some(source) = doc
        .raw_entity(&link.instance)
        .and_then(|e| e.prefab.as_ref())
        .map(|p| p.source.clone())
    else {
        return;
    };
    let path = source
        .uid
        .as_ref()
        .and_then(|u| doc.prefab_uids.get(u))
        .cloned()
        .unwrap_or_else(|| source.path.clone());
    let Some(text) = doc.prefab_texts.get(&path).cloned() else {
        log(world, format!("프리팹 {path}를 읽지 못했습니다"));
        return;
    };
    let shown = doc.entity(key).cloned();
    let result = SceneDoc::parse(&text)
        .map_err(|e| e.to_string())
        .and_then(|before| {
            let root = prefab::prefab_root(&before, &path)
                .map_err(|e| e.to_string())?
                .key
                .clone();
            let target = if link.local.is_empty() {
                root
            } else {
                format!("{root}/{}", link.local)
            };
            let mut after = before.clone();
            let Some(entity) = after.entities.iter_mut().find(|e| e.key == target) else {
                return Err(format!(
                    "`{target}`가 {path}에 직접 있지 않습니다 (안쪽 프리팹의 엔티티는 그 프리팹을 열어 고치세요)"
                ));
            };
            for name in &names {
                let value = shown
                    .as_ref()
                    .and_then(|e| e.components.iter().find(|(n, _)| n == name))
                    .map(|(_, v)| v.clone());
                entity.components.retain(|(n, _)| n != name);
                if let Some(value) = value {
                    entity.components.push((name.clone(), value));
                }
            }
            entity.components.sort_by(|a, b| a.0.cmp(&b.0));
            Ok(crate::text::render_preserving(&text, &before, &after))
        });
    let new_text = match result {
        Ok(t) => t,
        Err(e) => {
            log(world, format!("프리팹에 적용 실패: {e}"));
            return;
        }
    };
    let file = assets.join(&path);
    if let Err(e) = engine_platform::fs::write_output_file(&file, new_text.as_bytes()) {
        log(world, format!("프리팹 쓰기 실패 {}: {e}", file.display()));
        return;
    }
    if let Some(doc) = world.resource_mut::<EditorDoc>() {
        doc.prefab_texts.insert(path.clone(), new_text);
    }
    let ops = names
        .iter()
        .map(|name| EditOp::SetPrefabOverride {
            instance: link.instance.clone(),
            local: link.local.clone(),
            name: name.clone(),
            value: None,
            removed: false,
        })
        .collect();
    edit(
        world,
        &format!("{key} 프리팹에 적용 ({}) → {path}", names.join(", ")),
        EditOp::Batch(ops),
    );
    preview::rebuild(world);
}
