//! 선택 동작: 하나·여럿·넣고 빼기·범위, 없어진 엔티티 정리.

use engine_ecs::World;
use engine_ui::egui;

use super::{Action, apply_one};
use crate::EditorState;
use crate::doc::EditorDoc;

/// 하나를 고르거나(`None` = 해제) 함께 선택을 지운다.
pub(super) fn select(world: &mut World, key: Option<String>) {
    if let Some(s) = world.resource_mut::<EditorState>() {
        s.selected = key;
        s.extra.clear();
        s.drag = None;
    }
}

/// 문서에 없는 엔티티를 선택에서 뺀다.
pub(super) fn drop_missing_selection(world: &mut World) {
    let (missing, gone) = match (
        world.resource::<EditorState>(),
        world.resource::<EditorDoc>(),
    ) {
        (Some(s), Some(d)) => (
            s.selected.as_ref().is_some_and(|k| d.entity(k).is_none()),
            s.extra
                .iter()
                .filter(|k| d.entity(k).is_none())
                .cloned()
                .collect::<Vec<_>>(),
        ),
        _ => (false, Vec::new()),
    };
    if let Some(s) = world.resource_mut::<EditorState>() {
        s.extra.retain(|k| !gone.contains(k));
        if missing {
            s.selected = if s.extra.is_empty() {
                None
            } else {
                Some(s.extra.remove(0))
            };
        }
    }
}

/// 겹치지 않게 여럿 고른다 (첫 키가 주 선택).
pub(super) fn select_many(world: &mut World, keys: Vec<String>) {
    let mut unique: Vec<String> = Vec::new();
    for k in keys {
        if !unique.contains(&k) {
            unique.push(k);
        }
    }
    if let Some(s) = world.resource_mut::<EditorState>() {
        let mut keys = unique.into_iter();
        s.selected = keys.next();
        s.extra = keys.collect();
        s.drag = None;
    }
}

/// 선택에 넣거나 뺀다.
pub(super) fn toggle_select(world: &mut World, key: String) {
    let Some(s) = world.resource_mut::<EditorState>() else {
        return;
    };
    s.drag = None;
    if s.selected.is_none() {
        s.selected = Some(key);
    } else if s.selected.as_deref() == Some(key.as_str()) {
        s.selected = if s.extra.is_empty() {
            None
        } else {
            Some(s.extra.remove(0))
        };
    } else if s.extra.contains(&key) {
        s.extra.retain(|k| *k != key);
    } else {
        s.extra.push(key);
    }
}

/// 주 선택부터 `key`까지 계층 순서로 고른다.
pub(super) fn select_range(world: &mut World, key: &str) {
    let order: Vec<String> = world
        .resource::<EditorDoc>()
        .map_or_default(|d| d.shown().entities.iter().map(|e| e.key.clone()).collect());
    let Some(primary) = world
        .resource::<EditorState>()
        .and_then(|s| s.selected.clone())
    else {
        apply_one(world, Action::Select(Some(key.to_owned())));
        return;
    };
    let (Some(a), Some(b)) = (
        order.iter().position(|k| *k == primary),
        order.iter().position(|k| k == key),
    ) else {
        return;
    };
    let (from, to) = (a.min(b), a.max(b));
    let mut keys = vec![primary.clone()];
    keys.extend(order[from..=to].iter().filter(|k| **k != primary).cloned());
    select_many(world, keys);
}

/// 선택 중 자기 조상이 함께 선택된 것은 뺀다 (조상과 함께 지워지고 복제되므로).
pub(super) fn selection_roots(world: &World) -> Vec<String> {
    let (Some(state), Some(doc)) = (
        world.resource::<EditorState>(),
        world.resource::<EditorDoc>(),
    ) else {
        return Vec::new();
    };
    let keys = state.selection();
    keys.iter()
        .filter(|k| !keys.iter().any(|a| a != *k && doc.is_ancestor(a, k)))
        .cloned()
        .collect()
}

/// 화면 사각형 안에 위치가 보이는 엔티티를 문서 순서로 고른다 (프리팹 안 엔티티 제외).
pub(super) fn select_rect(world: &mut World, rect: [f32; 4], add: bool) {
    let (Some(camera), Some(screen)) = (
        world.resource::<crate::viewport::EditorCamera>().cloned(),
        world.resource::<EditorState>().map(|s| s.screen),
    ) else {
        return;
    };
    let proj = crate::viewport::Projection::new(&camera, egui::vec2(screen.0, screen.1));
    let area = egui::Rect::from_two_pos(egui::pos2(rect[0], rect[1]), egui::pos2(rect[2], rect[3]));
    let inside: Vec<String> = world
        .query::<(&engine_scene::SceneKey, &engine_transform::GlobalTransform)>()
        .filter(|(_, global)| {
            proj.to_screen(global.translation)
                .is_some_and(|p| area.contains(p))
        })
        .map(|(key, _)| key.key.clone())
        .collect();
    let (Some(state), Some(doc)) = (
        world.resource::<EditorState>(),
        world.resource::<EditorDoc>(),
    ) else {
        return;
    };
    let mut keys = if add { state.selection() } else { Vec::new() };
    keys.extend(
        doc.shown()
            .entities
            .iter()
            .filter(|e| inside.contains(&e.key) && !doc.is_part(&e.key))
            .map(|e| e.key.clone()),
    );
    select_many(world, keys);
}
