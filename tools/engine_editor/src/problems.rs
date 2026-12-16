//! 문제 목록: 열린 씬을 스키마·에셋 색인과 맞춰 본 결과 (값 종류 오류, 없는 부모, 깨진 참조, 못 읽은 프리팹).

use engine_ecs::World;

use crate::doc::EditorDoc;
use crate::schema::EditorSchema;

/// 문제 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// 문제가 있는 엔티티 키 (씬 전체의 문제면 없음).
    pub key: Option<String>,
    /// 엔티티 안의 위치 (`Sprite.image`).
    pub at: String,
    /// 내용.
    pub message: String,
}

/// 열린 씬의 문제 목록 (문서나 에셋 색인이 바뀌면 다시 만든다).
#[derive(Debug, Default)]
pub struct Problems {
    /// 문제들.
    pub list: Vec<Problem>,
    /// 목록을 만든 때의 (문서 `revision`, 스키마 컴포넌트 수, 에셋 수).
    stamp: Option<(u64, usize, usize)>,
}

/// 스키마 검증 위치 `entities.<키>.components.<컴포넌트>.<필드>`를 (키, 나머지)로 나눈다.
fn split_path(path: &str) -> (Option<String>, String) {
    let Some(rest) = path.strip_prefix("entities.") else {
        return (None, path.to_owned());
    };
    if let Some((key, at)) = rest.split_once(".components.") {
        (Some(key.to_owned()), at.to_owned())
    } else if let Some(key) = rest.strip_suffix(".parent") {
        (Some(key.to_owned()), "parent".to_owned())
    } else {
        (Some(rest.to_owned()), String::new())
    }
}

/// 문서를 스키마·에셋 색인과 맞춰 문제를 모은다.
#[must_use]
pub fn check(
    doc: &EditorDoc,
    schema: &EditorSchema,
    index: Option<&engine_asset::AssetIndex>,
) -> Vec<Problem> {
    let mut list = Vec::new();
    if let Some(error) = &doc.view_error {
        list.push(Problem {
            key: None,
            at: "프리팹".to_owned(),
            message: error.clone(),
        });
    }
    if !schema.schema.components.is_empty() {
        list.extend(
            schema
                .schema
                .validate(doc.shown())
                .into_iter()
                .map(|issue| {
                    let (key, at) = split_path(&issue.path);
                    let message = match issue.message.split_once(" (등록된 것:") {
                        Some((head, _)) => head.to_owned(),
                        None => issue.message,
                    };
                    Problem { key, at, message }
                }),
        );
    }
    if let Some(index) = index {
        list.extend(
            engine_project::assets::check_refs("", &doc.scene, index)
                .into_iter()
                .map(|issue| {
                    let (key, at) = issue
                        .at
                        .split_once("  ")
                        .map_or((None, issue.at.clone()), |(k, a)| {
                            (Some(k.to_owned()), a.to_owned())
                        });
                    Problem {
                        key,
                        at,
                        message: issue.message,
                    }
                }),
        );
    }
    list
}

/// 문서·스키마·에셋 색인이 바뀌었으면 목록을 다시 만든다 (`Update`).
pub fn refresh(world: &mut World) {
    let Some(doc) = world.resource::<EditorDoc>() else {
        return;
    };
    let server = world.resource::<engine_asset::AssetServer>();
    let schema = world.resource::<EditorSchema>();
    let stamp = (
        doc.revision,
        schema.map_or(0, |s| s.schema.components.len()),
        server.map_or(0, |s| s.index().iter().count()),
    );
    if doc.view_revision != Some(doc.revision)
        || world
            .resource::<Problems>()
            .is_some_and(|p| p.stamp == Some(stamp))
    {
        return;
    }
    let fallback = EditorSchema::default();
    let list = check(
        doc,
        schema.unwrap_or(&fallback),
        server.map(engine_asset::AssetServer::index),
    );
    world.insert_resource(Problems {
        list,
        stamp: Some(stamp),
    });
}

/// 문제 목록 JSON.
#[must_use]
pub fn to_json(world: &World) -> serde_json::Value {
    let rows: Vec<serde_json::Value> = world.resource::<Problems>().map_or_default(|p| {
        p.list
            .iter()
            .map(|p| serde_json::json!({ "key": p.key, "at": p.at, "message": p.message }))
            .collect()
    });
    serde_json::json!(rows)
}

#[cfg(test)]
mod tests {
    use super::split_path;

    #[test]
    fn schema_issue_path_splits_into_entity_key_and_field() {
        assert_eq!(
            split_path("entities.hero/pet.components.Health.max"),
            (Some("hero/pet".to_owned()), "Health.max".to_owned())
        );
        assert_eq!(
            split_path("entities.slime.parent"),
            (Some("slime".to_owned()), "parent".to_owned())
        );
    }
}
