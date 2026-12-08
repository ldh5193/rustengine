//! 문서 → 미리 보기 월드. 문서가 원본이고, 엔진이 등록한 컴포넌트만 만든다.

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
    /// 문서 키 → 엔티티.
    #[must_use]
    pub fn entity(&self, key: &str) -> Option<Entity> {
        self.entities.get(key).copied()
    }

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
    let mut edited_terrains = Vec::new();
    for (key, entity) in preview.entities.drain() {
        if let Some(t) = world.get::<engine_terrain::Terrain>(entity)
            && t.data.edits > 0
        {
            edited_terrains.push((key, t.data.clone()));
        }
        world.despawn_recursive(entity);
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
                for (key, mut data) in edited_terrains {
                    if let Some(t) = preview
                        .entities
                        .get(&key)
                        .and_then(|e| world.get_mut::<engine_terrain::Terrain>(*e))
                    {
                        data.dirty.shape = true;
                        data.dirty.albedo = true;
                        t.data = data;
                    }
                }
            }
            Err(e) => preview.error = Some(e.to_string()),
        }
        world.insert_resource(registry);
    }
    world.insert_resource(preview);
}

/// 에셋 미리 보기 엔티티 (문서와 따로, 다음 미리 보기나 빈 경로에서 지운다).
#[derive(Debug, Default)]
pub struct AssetPreview {
    /// 미리 보는 엔티티
    pub entity: Option<Entity>,
    /// 에셋 경로
    pub path: String,
}

fn first_clip(world: &mut World, path: &str) -> String {
    world
        .resource_mut::<engine_asset::AssetServer>()
        .and_then(|server| {
            let id = server.resolve(&engine_asset::AssetRef::path(path))?;
            server.read_text(id).ok()
        })
        .and_then(|text| engine::anim::SpriteSheet::parse(&text).ok())
        .and_then(|sheet| sheet.clips.first().map(|c| c.name.clone()))
        .unwrap_or_default()
}

/// 에셋을 뷰포트 가운데에 띄운다: 파티클 효과는 계속 뿜고, 시트는 클립을 재생하고, 이미지는 그대로.
pub fn preview_asset(world: &mut World, path: &str, clip: Option<&str>) {
    if !world.contains_resource::<AssetPreview>() {
        world.insert_resource(AssetPreview::default());
    }
    if let Some(old) = world
        .resource_mut::<AssetPreview>()
        .and_then(|p| p.entity.take())
    {
        world.despawn_recursive(old);
    }
    if path.is_empty() {
        return;
    }
    let center = world
        .resource::<crate::viewport::EditorCamera>()
        .map_or(glam::DVec3::ZERO, |c| c.center.extend(50.0));
    let transform = engine::prelude::Transform::from_translation(center);
    let entity = if path.ends_with(engine_asset::PARTICLE_SUFFIX) {
        world.spawn((transform, engine::particles::ParticleEmitter::new(path)))
    } else if path.ends_with(engine_asset::SHEET_SUFFIX) {
        let clip = clip.map_or_else(|| first_clip(world, path), str::to_owned);
        let animator = engine::anim::SpriteAnimator::new(path, clip);
        world.spawn((
            transform,
            engine::prelude::Sprite {
                size: glam::Vec2::ZERO,
                ..engine::prelude::Sprite::default()
            },
            animator,
        ))
    } else {
        world.spawn((
            transform,
            engine::prelude::Sprite {
                size: glam::Vec2::ZERO,
                image: Some(engine_asset::AssetRef::path(path)),
                ..engine::prelude::Sprite::default()
            },
        ))
    };
    if let Some(p) = world.resource_mut::<AssetPreview>() {
        p.entity = Some(entity);
        path.clone_into(&mut p.path);
    }
    if let Some(s) = world.resource_mut::<crate::EditorState>() {
        s.log(format!("미리 보기: {path}"));
    }
}
