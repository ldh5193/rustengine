//! 문서 → 미리 보기 월드. 문서가 진실이고 ECS 월드는 화면에 그리기 위한 사본이다.
//!
//! 에디터가 아는(엔진이 등록한) 컴포넌트만 실제로 만든다 — `Transform`, `Sprite`, `Mesh3d`, 광원, `GltfScene`...
//! 게임 전용 컴포넌트는 문서에만 있다. 씬의 카메라는 만들지 않는다(에디터 카메라로 본다).

use std::collections::HashMap;

use engine_ecs::{Entity, World};
use engine_scene::{SceneDoc, SceneEntityDoc, TypeRegistry, spawn_scene};

use crate::doc::EditorDoc;

/// 미리 보기에 넣지 않는 컴포넌트 (에디터가 대신 그림).
const SKIPPED: [&str; 2] = ["Camera2d", "Camera3d"];

/// 문서 키 ↔ 미리 보기 엔티티.
#[derive(Debug, Default)]
pub struct Preview {
    /// 키 → 엔티티.
    pub entities: HashMap<String, Entity>,
    /// 마지막으로 맞춘 문서 `revision` (`None` = 아직 안 맞춤).
    pub revision: Option<u64>,
    /// 마지막 동기화 실패 (표시용).
    pub error: Option<String>,
}

impl Preview {
    /// 엔티티 → 문서 키.
    #[must_use]
    pub fn key_of(&self, entity: Entity) -> Option<&str> {
        self.entities
            .iter()
            .find(|(_, e)| **e == entity)
            .map(|(k, _)| k.as_str())
    }
}

/// 레지스트리에 있는 컴포넌트만 남긴 문서.
#[must_use]
pub fn filter(doc: &SceneDoc, registry: &TypeRegistry) -> SceneDoc {
    SceneDoc {
        entities: doc
            .entities
            .iter()
            .map(|e| SceneEntityDoc {
                key: e.key.clone(),
                parent: e.parent.clone(),
                components: e
                    .components
                    .iter()
                    .filter(|(n, _)| registry.get(n).is_some() && !SKIPPED.contains(&n.as_str()))
                    .cloned()
                    .collect(),
                prefab: e.prefab.clone(),
            })
            .collect(),
    }
}

/// 문서가 바뀌었으면 미리 보기를 다시 만든다 (`Update` 끝, 독점 시스템).
pub fn sync_preview(world: &mut World) {
    let Some(revision) = world.resource::<EditorDoc>().map(|d| d.revision) else {
        return;
    };
    if world
        .resource::<Preview>()
        .is_some_and(|p| p.revision == Some(revision))
    {
        return;
    }
    rebuild(world);
}

/// 미리 보기를 지금 다시 만든다.
pub fn rebuild(world: &mut World) {
    let Some(mut preview) = world.remove_resource::<Preview>() else {
        return;
    };
    for (_, entity) in preview.entities.drain() {
        world.despawn_recursive(entity); // glTF가 펼친 Transient 자식까지
    }
    let (doc, revision) = match world.resource::<EditorDoc>() {
        Some(d) => (d.shown().clone(), d.revision),
        None => (SceneDoc::default(), 0),
    };
    preview.revision = Some(revision);
    if let Some(registry) = world.remove_resource::<TypeRegistry>() {
        let filtered = filter(&doc, &registry);
        match spawn_scene(world, &registry, &filtered) {
            Ok(report) => {
                preview.entities = report.entities.into_iter().collect();
                preview.error = None;
            }
            Err(e) => preview.error = Some(e.to_string()),
        }
        world.insert_resource(registry);
    }
    world.insert_resource(preview);
}
