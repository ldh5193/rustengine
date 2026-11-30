//! 월드 ↔ 씬 문서.
//!
//! - [`snapshot`]: 월드 → 씬 문서 (기본값 생략, 이름순, 안정적인 키)
//! - [`spawn_scene`]: 씬 문서 → 월드 (빠진 필드는 기본값, 실패하면 이번에 만든 엔티티를 모두 되돌림)
//! - [`spawn_expanded`]: 프리팹을 펼친 문서 → 월드 + 프리팹 링크(`PrefabInstance`·`PrefabPart`)
//!
//! 스냅샷은 프리팹에서 온 엔티티를 따로 쓰지 않고, 원본 값과 비교해 바뀐 필드만 인스턴스의 덮어쓰기로 되돌린다.

use std::collections::{HashMap, HashSet};

use engine_ecs::{ChildOf, Children, Component, Entity, Name, World};

use crate::defaults::{fill_defaults, strip_defaults};
use crate::doc::{SceneDoc, SceneEntityDoc, SceneError};
use crate::prefab::{Expanded, PrefabInstance, PrefabOverride, PrefabPart, PrefabUse, delta};
use crate::registry::TypeRegistry;

/// 씬에서 온 엔티티의 키와 파일 속 순서. 다시 저장할 때 같은 키·같은 순서로 써서 diff를 깨끗하게 유지한다.
/// 런타임 전용이라 씬 파일에는 저장되지 않는다.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub struct SceneKey {
    /// 파일 속 키.
    pub key: String,
    /// 파일 속 순서.
    pub order: u32,
}

/// 씬 로드 결과.
#[derive(Debug, Default)]
pub struct LoadReport {
    /// (키, 만들어진 엔티티).
    pub entities: Vec<(String, Entity)>,
    /// 무시된 항목 (등록되지 않은 컴포넌트, 알 수 없는 필드).
    pub warnings: Vec<String>,
}

/// 실행 중에 만들어지는 엔티티 표시: 씬 저장·`clear_scene_entities`에서 빠진다 (예: glTF를 펼친 자식들 —
/// 저장하면 다시 로드할 때 두 벌이 된다). UE의 `Transient` 플래그.
#[derive(engine_ecs::Component, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Transient;

fn is_scene_entity(world: &World, registry: &TypeRegistry, entity: Entity) -> bool {
    if world.has::<Transient>(entity) {
        return false;
    }
    world.has::<SceneKey>(entity)
        || world.has::<ChildOf>(entity)
        || world.has::<Children>(entity)
        || registry.iter().any(|r| r.present(world, entity))
}

fn slug(name: &str) -> String {
    let slug: String = name
        .trim()
        .chars()
        .map(|c| {
            if c.is_whitespace() || c == '/' {
                '_'
            } else {
                c.to_ascii_lowercase()
            }
        })
        .collect();
    if slug.is_empty() {
        "entity".to_owned()
    } else {
        slug
    }
}

struct Keys<'w> {
    world: &'w World,
    members: HashSet<Entity>,
    assigned: HashMap<Entity, String>,
    used: HashSet<String>,
}

impl Keys<'_> {
    fn claim(&mut self, base: &str) -> String {
        let mut key = base.to_owned();
        let mut n = 2;
        while self.used.contains(&key) {
            key = format!("{base}#{n}");
            n += 1;
        }
        self.used.insert(key.clone());
        key
    }

    fn key_of(&mut self, entity: Entity) -> String {
        if let Some(key) = self.assigned.get(&entity) {
            return key.clone();
        }
        let base = match self.world.get::<Name>(entity) {
            Some(name) => slug(name.as_str()),
            None => format!("entity_{}", entity.index()),
        };
        let base = match self.world.parent(entity) {
            Some(parent) if self.members.contains(&parent) => {
                format!("{}/{base}", self.key_of(parent))
            }
            _ => base,
        };
        let key = self.claim(&base);
        self.assigned.insert(entity, key.clone());
        key
    }
}

/// 월드를 씬 문서로 만든다.
///
/// 대상: 등록된 컴포넌트·부모 관계·씬 키 중 하나라도 가진 엔티티.
/// 순서: 씬에서 온 엔티티는 파일 순서, 새 엔티티는 그 뒤에 생성 순서.
/// 키: 씬에서 온 엔티티는 원래 키, 새 엔티티는 `부모키/이름`(소문자).
#[must_use]
pub fn snapshot(world: &World, registry: &TypeRegistry) -> SceneDoc {
    let mut entities: Vec<Entity> = world
        .iter_entities()
        .filter(|&e| is_scene_entity(world, registry, e))
        .collect();
    entities.sort_by_key(|&e| {
        let order = world.get::<SceneKey>(e).map_or(u32::MAX, |k| k.order);
        (order, e.index())
    });

    let mut keys = Keys {
        world,
        members: entities.iter().copied().collect(),
        assigned: HashMap::new(),
        used: HashSet::new(),
    };
    // 씬에서 온 키를 먼저 확보해야 새 엔티티가 같은 키를 차지하지 않는다.
    for &e in &entities {
        if let Some(scene_key) = world.get::<SceneKey>(e) {
            let key = keys.claim(&scene_key.key);
            keys.assigned.insert(e, key);
        }
    }

    let docs = entities
        .iter()
        .map(|&e| {
            let key = keys.key_of(e);
            let parent = world
                .parent(e)
                .filter(|p| keys.members.contains(p))
                .map(|p| keys.key_of(p));
            let components = registry
                .iter()
                .filter_map(|r| {
                    r.value_of(world, e)
                        .map(|v| (r.name().to_owned(), strip_defaults(&v, r.default_value())))
                })
                .collect();
            SceneEntityDoc {
                key,
                parent,
                components,
                prefab: None,
            }
        })
        .collect();
    SceneDoc {
        entities: fold_prefabs(world, registry, &entities, docs),
    }
}

/// 프리팹 부품 하나의 (덮어쓸 부분 값, 뺀 컴포넌트): 원본 값과 지금 값의 차이.
fn part_delta(
    world: &World,
    registry: &TypeRegistry,
    entity: Entity,
    part: &PrefabPart,
) -> (Vec<(String, engine_reflect::Value)>, Vec<String>) {
    let mut components = Vec::new();
    let mut removed = Vec::new();
    for registration in registry.iter() {
        let name = registration.name();
        let base = part.base.iter().find(|(n, _)| n == name).map(|(_, v)| v);
        match (registration.value_of(world, entity), base) {
            (Some(current), Some(base)) => {
                if let Some(d) = delta(&current, base) {
                    components.push((name.to_owned(), d));
                }
            }
            (Some(current), None) => components.push((
                name.to_owned(),
                strip_defaults(&current, registration.default_value()),
            )),
            (None, Some(_)) => removed.push(name.to_owned()),
            (None, None) => {}
        }
    }
    (components, removed)
}

/// 프리팹 부품을 인스턴스로 되접는다. 루트가 사라진 부품은 보통 엔티티로 남는다.
fn fold_prefabs(
    world: &World,
    registry: &TypeRegistry,
    entities: &[Entity],
    mut docs: Vec<SceneEntityDoc>,
) -> Vec<SceneEntityDoc> {
    let mut roots: HashMap<&str, usize> = HashMap::new();
    for (i, &e) in entities.iter().enumerate() {
        if let Some(part) = world.get::<PrefabPart>(e)
            && part.local.is_empty()
            && world.has::<PrefabInstance>(e)
        {
            roots.insert(part.instance.as_str(), i);
        }
    }
    if roots.is_empty() {
        return docs;
    }
    let mut folded = vec![false; docs.len()];
    let mut overrides: HashMap<usize, Vec<(String, PrefabOverride)>> = HashMap::new();
    for (i, &e) in entities.iter().enumerate() {
        let Some(part) = world.get::<PrefabPart>(e) else {
            continue;
        };
        let Some(&root) = roots.get(part.instance.as_str()) else {
            continue;
        };
        let (components, removed) = part_delta(world, registry, e, part);
        if part.local.is_empty() {
            let Some(instance) = world.get::<PrefabInstance>(e) else {
                continue;
            };
            docs[i].components = components;
            docs[i].prefab = Some(PrefabUse {
                source: instance.source.clone(),
                removed,
                overrides: Vec::new(),
            });
        } else {
            folded[i] = true;
            let o = PrefabOverride {
                components,
                removed,
            };
            if !o.is_empty() {
                overrides
                    .entry(root)
                    .or_default()
                    .push((part.local.clone(), o));
            }
        }
    }
    for (root, list) in overrides {
        if let Some(prefab) = docs[root].prefab.as_mut() {
            prefab.overrides = list;
        }
    }
    docs.into_iter()
        .zip(folded)
        .filter_map(|(doc, folded)| (!folded).then_some(doc))
        .collect()
}

/// 씬 대상 엔티티([`snapshot`]이 저장하는 것)를 모두 지운다. 지운 수를 돌려준다 (라이브 재시작 복원 전에 쓴다).
pub fn clear_scene_entities(world: &mut World, registry: &TypeRegistry) -> usize {
    let targets: Vec<Entity> = world
        .iter_entities()
        .filter(|&e| is_scene_entity(world, registry, e))
        .collect();
    let before = world.entity_count();
    for entity in targets {
        world.despawn(entity);
    }
    before - world.entity_count()
}

/// 씬 문서의 엔티티를 월드에 만든다. 실패하면 이번에 만든 엔티티를 모두 지우고 에러를 돌려준다.
///
/// # Errors
/// 컴포넌트 값이 타입과 맞지 않거나, 부모 키가 없거나, 순환이 있으면 [`SceneError`].
pub fn spawn_scene(
    world: &mut World,
    registry: &TypeRegistry,
    doc: &SceneDoc,
) -> Result<LoadReport, SceneError> {
    if let Some(instance) = doc.entities.iter().find(|e| e.prefab.is_some()) {
        return Err(SceneError::Shape {
            path: format!("entities.{}.prefab", instance.key),
            message:
                "프리팹 인스턴스는 먼저 펼쳐야 합니다 (load_scene, 또는 prefab::expand → spawn_expanded)"
                    .to_owned(),
        });
    }
    let mut report = LoadReport::default();
    if let Err(error) = spawn_inner(world, registry, doc, &mut report) {
        for &(_, entity) in &report.entities {
            world.despawn(entity);
        }
        return Err(error);
    }
    for warning in &report.warnings {
        tracing::warn!(target: "engine::scene", "{warning}");
    }
    Ok(report)
}

fn spawn_inner(
    world: &mut World,
    registry: &TypeRegistry,
    doc: &SceneDoc,
    report: &mut LoadReport,
) -> Result<(), SceneError> {
    let mut by_key = HashMap::new();
    for (order, entity_doc) in doc.entities.iter().enumerate() {
        let order = u32::try_from(order).unwrap_or(u32::MAX);
        let entity = world.spawn(SceneKey {
            key: entity_doc.key.clone(),
            order,
        });
        report.entities.push((entity_doc.key.clone(), entity));
        by_key.insert(entity_doc.key.as_str(), entity);
        for (name, value) in &entity_doc.components {
            let path = format!("entities.{}.components.{name}", entity_doc.key);
            let Some(registration) = registry.get(name) else {
                report
                    .warnings
                    .push(format!("{path}: 등록되지 않은 컴포넌트 (무시)"));
                continue;
            };
            let full = fill_defaults(
                registration.default_value(),
                value,
                &path,
                &mut report.warnings,
            );
            registration
                .insert(world, entity, &full)
                .map_err(|source| SceneError::Component { path, source })?;
        }
    }
    for entity_doc in &doc.entities {
        let Some(parent_key) = &entity_doc.parent else {
            continue;
        };
        let Some(&parent) = by_key.get(parent_key.as_str()) else {
            return Err(SceneError::UnknownParent {
                child: entity_doc.key.clone(),
                parent: parent_key.clone(),
            });
        };
        if let Some(&child) = by_key.get(entity_doc.key.as_str()) {
            world.set_parent(child, parent)?;
        }
    }
    Ok(())
}

/// 프리팹을 펼친 문서를 월드에 만들고, 프리팹에서 온 엔티티에 링크(`PrefabPart`, 루트에 `PrefabInstance`)를 붙인다.
/// 링크의 원본 값은 타입을 한 번 거친 전체 값이라, 스냅샷이 바뀐 필드만 정확히 골라낸다.
///
/// # Errors
/// [`spawn_scene`]과 같음.
pub fn spawn_expanded(
    world: &mut World,
    registry: &TypeRegistry,
    expanded: &Expanded,
) -> Result<LoadReport, SceneError> {
    let report = spawn_scene(world, registry, &expanded.doc)?;
    for ((_, entity), link) in report.entities.iter().zip(&expanded.links) {
        let Some(link) = link else {
            continue;
        };
        let base = link
            .base
            .iter()
            .filter_map(|(name, partial)| {
                let registration = registry.get(name)?;
                let full =
                    fill_defaults(registration.default_value(), partial, "", &mut Vec::new());
                registration
                    .canonical(&full)
                    .ok()
                    .map(|v| (name.clone(), v))
            })
            .collect();
        world.insert(
            *entity,
            PrefabPart {
                instance: link.instance.clone(),
                local: link.local.clone(),
                base,
            },
        );
        if link.local.is_empty()
            && let Some((_, source)) = expanded.instances.iter().find(|(k, _)| *k == link.instance)
        {
            world.insert(
                *entity,
                PrefabInstance {
                    source: source.clone(),
                },
            );
        }
    }
    Ok(report)
}
