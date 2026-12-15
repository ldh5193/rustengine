//! 문서 편집 동작: 편집 적용(프리팹 덮어쓰기로 바꿈), 다중 편집, Undo·Redo.

use engine_ecs::World;
use engine_reflect::Value;
use engine_scene::prefab;

use super::common::with_doc;
use super::selection::drop_missing_selection;
use super::{Action, apply_one};
use crate::EditorState;
use crate::doc::{EditOp, EditorDoc, History};
use crate::schema::EditorSchema;

/// 편집을 문서 연산으로 바꾼다: 프리팹 안 엔티티의 컴포넌트 편집은 인스턴스 덮어쓰기가 된다.
///
/// # Errors
/// 프리팹 안 엔티티를 옮기거나 지우려 할 때 (이유 문장).
pub fn resolve_edit(doc: &EditorDoc, schema: &EditorSchema, op: EditOp) -> Result<EditOp, String> {
    match op {
        EditOp::Batch(ops) => ops
            .into_iter()
            .map(|o| resolve_edit(doc, schema, o))
            .collect::<Result<Vec<_>, _>>()
            .map(EditOp::Batch),
        EditOp::SetComponent { key, name, value } => {
            let Some(link) = doc.link(&key).cloned() else {
                return Ok(EditOp::SetComponent { key, name, value });
            };
            let base = link
                .base
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| v.clone());
            let (value, removed) = match (value, base) {
                (Some(stored), Some(base)) => {
                    let full = prefab::normalize(&schema.filled(&name, &stored));
                    let base_full = prefab::normalize(&schema.filled(&name, &base));
                    (prefab::delta(&full, &base_full), false)
                }
                (Some(stored), None) => (Some(stored), false),
                (None, Some(_)) => (None, true),
                (None, None) => (None, false),
            };
            Ok(EditOp::SetPrefabOverride {
                instance: link.instance,
                local: link.local,
                name,
                value,
                removed,
            })
        }
        EditOp::SetParent { key, .. }
        | EditOp::RemoveEntity { key }
        | EditOp::RenameEntity { key, .. }
            if doc.is_part(&key) =>
        {
            Err(format!(
                "`{key}`는 프리팹 안 엔티티라 옮기거나 지울 수 없습니다 (프리팹 파일을 열어 고치거나, 인스턴스를 풀기)"
            ))
        }
        other => Ok(other),
    }
}

/// 편집 하나를 적용한다 (`gesture`가 같으면 앞 편집과 Undo 한 칸).
pub(super) fn apply_edit(
    world: &mut World,
    schema: &EditorSchema,
    label: &str,
    op: EditOp,
    gesture: Option<&str>,
) {
    with_doc(world, |doc, history, state| {
        let op = match resolve_edit(doc, schema, op) {
            Ok(op) => op,
            Err(e) => {
                state.log(format!("편집 실패 ({label}): {e}"));
                return;
            }
        };
        let result = match gesture {
            Some(g) => history.apply_gesture(doc, label, g, op),
            None => history.apply(doc, label, op),
        };
        if let Err(e) = result {
            state.log(format!("편집 실패 ({label}): {e}"));
        }
    });
}

/// 진행 중인 손동작을 끝낸다.
pub(super) fn end_gesture(world: &mut World) {
    if let Some(h) = world.resource_mut::<History>() {
        h.end_gesture();
    }
}

/// 마지막 편집을 되돌리고 없어진 엔티티를 선택에서 뺀다.
pub(super) fn undo(world: &mut World) {
    with_doc(world, |doc, history, state| match history.undo(doc) {
        Some(label) => state.log(format!("되돌림: {label}")),
        None => state.log("되돌릴 것이 없습니다"),
    });
    drop_missing_selection(world);
}

/// 되돌린 편집을 다시 하고 없어진 엔티티를 선택에서 뺀다.
pub(super) fn redo(world: &mut World) {
    with_doc(world, |doc, history, state| match history.redo(doc) {
        Some(label) => state.log(format!("다시 함: {label}")),
        None => state.log("다시 할 것이 없습니다"),
    });
    drop_missing_selection(world);
}

/// 다중 편집: 주 선택의 새 값과 지금 값의 차이(바꾼 필드)를 다른 선택에도 같은 값으로 얹는다.
pub(super) fn edit_all(
    world: &mut World,
    schema: &EditorSchema,
    label: String,
    key: &str,
    name: &str,
    value: &Value,
    gesture: Option<String>,
) {
    let others: Vec<String> = world
        .resource::<EditorState>()
        .map_or_default(|s| s.selection().into_iter().filter(|k| k != key).collect());
    let Some(doc) = world.resource::<EditorDoc>() else {
        return;
    };
    let new_full = prefab::normalize(&schema.filled(name, value));
    let changed = doc
        .component(key, name)
        .map(|old| prefab::normalize(&schema.filled(name, old)))
        .and_then(|old| prefab::delta(&new_full, &old));
    let mut ops = vec![EditOp::SetComponent {
        key: key.to_owned(),
        name: name.to_owned(),
        value: Some(value.clone()),
    }];
    if let Some(changed) = &changed {
        for other in &others {
            let Some(stored) = doc.component(other, name) else {
                continue;
            };
            let merged = prefab::merge(&schema.filled(name, stored), changed);
            ops.push(EditOp::SetComponent {
                key: other.clone(),
                name: name.to_owned(),
                value: Some(schema.stored(name, &merged)),
            });
        }
    }
    let count = ops.len();
    let label = if count > 1 {
        format!("{label} ({count}개)")
    } else {
        label
    };
    apply_one(
        world,
        Action::Edit {
            label,
            op: EditOp::Batch(ops),
            gesture,
        },
    );
}
