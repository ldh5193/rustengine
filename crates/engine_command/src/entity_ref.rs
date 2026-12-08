//! 명령 인자의 엔티티 지정: 이름, 씬 키, ID 중 무엇이든.

use engine_ecs::{Entity, Name, World};
use engine_scene::SceneKey;
use serde_json::{Value as Json, json};

use crate::{CommandError, codes};

/// `"Slime"`(이름), `"hero/pet"`(씬 키), `"3v0"`(ID) 중 하나로 엔티티를 찾는다.
///
/// # Errors
/// `ENTITY_NOT_FOUND`, `AMBIGUOUS_ENTITY`.
pub fn resolve_entity(world: &mut World, text: &str) -> Result<Entity, CommandError> {
    let text = text.trim();
    if let Some(entity) = Entity::parse(text) {
        return if world.contains(entity) {
            Ok(entity)
        } else {
            Err(CommandError::new(
                codes::ENTITY_NOT_FOUND,
                format!("ID {entity}인 엔티티가 없습니다 (이미 삭제됐을 수 있음)"),
            )
            .hint("world.query로 현재 목록을 확인하세요"))
        };
    }
    let mut by_name: Vec<Entity> = world
        .query::<(Entity, &Name)>()
        .filter(|(_, name)| name.as_str() == text)
        .map(|(e, _)| e)
        .collect();
    if by_name.is_empty() {
        by_name = world
            .query::<(Entity, &SceneKey)>()
            .filter(|(_, key)| key.key == text)
            .map(|(e, _)| e)
            .collect();
    }
    match by_name.as_slice() {
        [one] => Ok(*one),
        [] => {
            let lower = text.to_lowercase();
            let similar: Vec<String> = world
                .query::<&Name>()
                .map(|n| n.as_str().to_owned())
                .filter(|n| {
                    let n = n.to_lowercase();
                    n.contains(&lower)
                        || lower.contains(&n)
                        || n.chars().next() == lower.chars().next()
                })
                .take(5)
                .collect();
            let mut hint = "world.query로 목록을 확인하세요".to_owned();
            if !similar.is_empty() {
                hint = format!("{hint}. 비슷한 이름: {}", similar.join(", "));
            }
            Err(CommandError::new(
                codes::ENTITY_NOT_FOUND,
                format!("`{text}`라는 이름·키·ID의 엔티티가 없습니다"),
            )
            .hint(hint))
        }
        many => {
            let ids: Vec<String> = many.iter().map(ToString::to_string).collect();
            Err(CommandError::new(
                codes::AMBIGUOUS_ENTITY,
                format!("`{text}` 이름의 엔티티가 {}개 있습니다", many.len()),
            )
            .hint(format!("ID로 지정하세요: {}", ids.join(", "))))
        }
    }
}

/// 엔티티 이름 JSON (없으면 `null`).
#[must_use]
pub fn name_of(world: &World, entity: Entity) -> Json {
    world
        .get::<Name>(entity)
        .map_or(Json::Null, |n| Json::from(n.as_str()))
}

/// 엔티티 요약 JSON (`id`, 있으면 `name`·`key`).
#[must_use]
pub fn describe_entity(world: &World, entity: Entity) -> Json {
    let mut out = json!({ "id": entity.to_string() });
    if let Some(name) = world.get::<Name>(entity) {
        out["name"] = Json::String(name.as_str().to_owned());
    }
    if let Some(key) = world.get::<SceneKey>(entity) {
        out["key"] = Json::String(key.key.clone());
    }
    out
}
