//! 복사·잘라내기·붙여넣기: 선택한 엔티티(자손 포함)를 에디터 안 클립보드로 옮긴다.

use engine_ecs::World;

use engine_reflect::Value;

use super::common::{edit, log, refuse_part};
use super::selection::{select_many, selection_roots};
use super::{Action, apply_one};
use crate::EditorState;
use crate::doc::{EditOp, EditorDoc};
use crate::schema::EditorSchema;

/// 선택한 엔티티들을 자손과 함께 클립보드에 담는다 (`cut`이면 담고 지운다).
pub(super) fn copy_selected(world: &mut World, cut: bool) {
    let mut keys = selection_roots(world);
    keys.retain(|k| !refuse_part(world, k, "복사할"));
    let Some(doc) = world.resource::<EditorDoc>() else {
        return;
    };
    let copied: Vec<_> = keys.iter().flat_map(|k| doc.subtree_entities(k)).collect();
    if copied.is_empty() {
        return;
    }
    let count = copied.len();
    if let Some(s) = world.resource_mut::<EditorState>() {
        s.clipboard = copied;
        s.log(format!("복사: 엔티티 {count}개"));
    }
    if cut {
        super::entity::delete_selected(world);
    }
}

/// 클립보드의 엔티티들을 새 키로 넣고 고른다.
pub(super) fn paste(world: &mut World) {
    let entities = world
        .resource::<EditorState>()
        .map_or_default(|s| s.clipboard.clone());
    let pasted = world
        .resource::<EditorDoc>()
        .and_then(|doc| doc.paste_op(&entities));
    let Some((op, roots)) = pasted else {
        log(world, "붙여넣을 것이 없습니다 (먼저 Ctrl+C)");
        return;
    };
    edit(world, &format!("붙여넣기 ({}개)", entities.len()), op);
    select_many(world, roots);
}

/// 컴포넌트의 저장 값을 컴포넌트 클립보드에 담는다.
pub(super) fn copy_component(world: &mut World, key: &str, name: &str) {
    let value = world
        .resource::<EditorDoc>()
        .and_then(|d| d.component(key, name).cloned());
    if let (Some(value), Some(s)) = (value, world.resource_mut::<EditorState>()) {
        s.component_clipboard = Some((name.to_owned(), value));
        s.log(format!("복사: {key}.{name}"));
    }
}

/// 컴포넌트 값을 바꾸는 편집을 낸다.
fn set_component(world: &mut World, label: String, key: &str, name: &str, value: Value) {
    apply_one(
        world,
        Action::Edit {
            label,
            op: EditOp::SetComponent {
                key: key.to_owned(),
                name: name.to_owned(),
                value: Some(value),
            },
            gesture: None,
        },
    );
}

/// 컴포넌트 클립보드의 값을 엔티티에 붙인다.
pub(super) fn paste_component(world: &mut World, key: &str) {
    let copied = world
        .resource::<EditorState>()
        .and_then(|s| s.component_clipboard.clone());
    let Some((name, value)) = copied else {
        log(world, "붙여넣을 컴포넌트가 없습니다");
        return;
    };
    set_component(world, format!("{key}.{name} 붙여넣기"), key, &name, value);
}

/// 컴포넌트를 스키마의 기본값으로 되돌린다.
pub(super) fn reset_component(world: &mut World, key: &str, name: &str) {
    let value = EditorSchema::of(world).new_component(name);
    set_component(world, format!("{key}.{name} 기본값으로"), key, name, value);
}
