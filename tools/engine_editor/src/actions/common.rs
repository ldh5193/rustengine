//! 동작 처리에 함께 쓰는 것: 문서 꺼내 쓰기, 편집 한 칸, 로그, 이름·키·위치 값.

use engine_ecs::{Name, World};
use engine_reflect::{Reflect, Value};
use engine_scene::SceneEntityDoc;
use glam::DVec3;

use crate::EditorState;
use crate::doc::{EditOp, EditorDoc, History};
use crate::schema::EditorSchema;

/// 이름 칸 값 (`Name("..")`).
#[must_use]
pub fn name_value(name: &str) -> Value {
    Name(name.to_owned()).to_value()
}

/// 엔티티 표시 이름: `Name` 컴포넌트, 없으면 키.
#[must_use]
pub fn display_name(entity: &SceneEntityDoc) -> String {
    entity
        .components
        .iter()
        .find(|(n, _)| n == "Name")
        .and_then(|(_, v)| match v {
            Value::String(s) => Some(s.clone()),
            Value::Tuple(items) => items.first().and_then(|v| v.as_str()).map(str::to_owned),
            _ => None,
        })
        .unwrap_or_else(|| entity.key.clone())
}

/// 키로 쓸 수 있게 다듬는다 (`My Ship` → `my_ship`).
#[must_use]
pub fn slug(text: &str) -> String {
    let s: String = text
        .trim()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '_' || c == '-' {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    if s.is_empty() { "entity".to_owned() } else { s }
}

/// `Transform` 저장 값 (위치만 채움).
pub(super) fn transform_value(schema: &EditorSchema, at: DVec3) -> Value {
    let axis = |v: f64| Value::F64(v);
    schema.stored(
        "Transform",
        &Value::Struct(vec![(
            "translation".to_owned(),
            Value::Struct(vec![
                ("x".to_owned(), axis(at.x)),
                ("y".to_owned(), axis(at.y)),
                ("z".to_owned(), axis(at.z)),
            ]),
        )]),
    )
}

/// 문서·Undo 스택·상태를 월드에서 꺼내 `f`에 넘기고 돌려놓는다.
pub(super) fn with_doc<R>(
    world: &mut World,
    f: impl FnOnce(&mut EditorDoc, &mut History, &mut EditorState) -> R,
) -> Option<R> {
    let mut doc = world.remove_resource::<EditorDoc>()?;
    let mut history = world.remove_resource::<History>().unwrap_or_default();
    let mut state = world.remove_resource::<EditorState>().unwrap_or_default();
    let result = f(&mut doc, &mut history, &mut state);
    world.insert_resource(doc);
    world.insert_resource(history);
    world.insert_resource(state);
    Some(result)
}

/// 편집 연산을 Undo 한 칸으로 적용하고 실패하면 로그에 남긴다.
pub(super) fn edit(world: &mut World, label: &str, op: EditOp) {
    with_doc(world, |doc, history, state| {
        if let Err(e) = history.apply(doc, label, op) {
            state.log(format!("편집 실패 ({label}): {e}"));
        }
    });
}

/// 프리팹 안 엔티티면 로그를 남기고 `true`.
pub(super) fn refuse_part(world: &mut World, key: &str, verb: &str) -> bool {
    let part = world
        .resource::<EditorDoc>()
        .is_some_and(|d| d.is_part(key));
    if part && let Some(s) = world.resource_mut::<EditorState>() {
        s.log(format!(
            "`{key}`는 프리팹 안 엔티티라 {verb} 수 없습니다 (인스턴스를 고르거나, 프리팹을 풀기)"
        ));
    }
    part
}

/// 에디터 로그에 한 줄 남긴다.
pub(super) fn log(world: &mut World, line: impl Into<String>) {
    if let Some(s) = world.resource_mut::<EditorState>() {
        s.log(line);
    }
}
