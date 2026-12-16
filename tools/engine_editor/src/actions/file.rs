//! 파일 동작: 새 씬, 열기, 저장.

use std::path::{Path, PathBuf};

use engine_ecs::World;
use engine_scene::{SceneDoc, prefab};

use super::common::with_doc;
use super::prefabs::load_prefabs;
use super::view::frame_key;
use crate::EditorState;
use crate::doc::EditorDoc;
use crate::preview;
use crate::project::{self, Project};
use crate::viewport::{EditorCamera, ViewMode};

/// 빈 문서로 바꾸고 Undo 스택과 선택을 비운다.
pub(super) fn new_scene(world: &mut World) {
    with_doc(world, |doc, history, state| {
        *doc = EditorDoc::default();
        history.clear();
        state.selected = None;
        state.log("새 씬");
    });
}

/// 문서를 파일에 쓰고(경로를 주면 다른 이름으로) 고친 지형도 함께 저장한다.
pub(super) fn save(world: &mut World, path: Option<PathBuf>) {
    let root = world
        .resource::<Project>()
        .map_or_default(|p| p.assets.clone());
    let mut saved = None;
    with_doc(world, |doc, _, state| {
        let Some(target) = path
            .map(|p| project::resolve(&root, &p))
            .or_else(|| doc.path.clone())
        else {
            state.log("저장할 경로가 없습니다 (editor.save {\"path\": ..})");
            return;
        };
        let text = doc.to_text();
        match engine_platform::fs::write_output_file(&target, text.as_bytes()) {
            Ok(()) => {
                doc.source = Some((text, doc.scene.clone()));
                doc.path = Some(target.clone());
                doc.saved_revision = doc.revision;
                state.log(format!("저장: {}", target.display()));
                saved = Some(target.clone());
            }
            Err(e) => state.log(format!("저장 실패 {}: {e}", target.display())),
        }
    });
    let edited = world
        .resource_mut::<EditorState>()
        .map_or_else(Vec::new, |s| std::mem::take(&mut s.terrain_edited));
    for key in edited {
        let entity = world
            .resource::<crate::preview::Preview>()
            .and_then(|p| p.entity(&key));
        let result = entity.map_or_else(
            || Err("미리 보기에 없음".to_owned()),
            |e| engine_terrain::save(world, e).map_err(|e| e.to_string()),
        );
        let message = match result {
            Ok(files) => format!("지형 저장: {}", files.join(", ")),
            Err(e) => format!("지형 저장 실패: {e}"),
        };
        if let Some(s) = world.resource_mut::<EditorState>() {
            s.log(message);
        }
    }
    if let Some(target) = saved {
        project::remember(world, &target);
        if target.to_string_lossy().ends_with(prefab::PREFAB_SUFFIX) {
            if let Some(server) = world.resource_mut::<engine_asset::AssetServer>() {
                server.rescan();
            }
            load_prefabs(world, true);
        }
    }
    project::scan_scenes(world);
}

/// 씬 파일을 읽어 문서를 바꾸고 카메라를 씬 카메라에 맞춘다.
pub(super) fn open(world: &mut World, path: &Path) {
    let root = world
        .resource::<Project>()
        .map_or_default(|p| p.assets.clone());
    let target = project::resolve(&root, path);
    let parsed = engine_platform::fs::read_text(&target)
        .map_err(|e| e.to_string())
        .and_then(|t| {
            SceneDoc::parse(&t)
                .map(|scene| (t, scene))
                .map_err(|e| e.to_string())
        });
    let mut is_3d = false;
    let mut opened = false;
    with_doc(world, |doc, history, state| match parsed {
        Ok((text, scene)) => {
            is_3d = scene.entities.iter().any(|e| {
                e.components.iter().any(|(n, _)| {
                    matches!(
                        n.as_str(),
                        "Mesh3d" | "GltfScene" | "Camera3d" | "DirectionalLight"
                    )
                })
            });
            *doc = EditorDoc {
                source: Some((text, scene.clone())),
                scene,
                path: Some(target.clone()),
                revision: doc.revision + 1,
                saved_revision: doc.revision + 1,
                ..EditorDoc::default()
            };
            history.clear();
            state.selected = None;
            opened = true;
            state.log(format!(
                "열기: {} (엔티티 {}개)",
                target.display(),
                doc.scene.entities.len()
            ));
        }
        Err(e) => state.log(format!("열기 실패 {}: {e}", target.display())),
    });
    if let Some(camera) = world.resource_mut::<EditorCamera>() {
        *camera = EditorCamera {
            mode: if is_3d {
                ViewMode::ThreeD
            } else {
                ViewMode::TwoD
            },
            entity: camera.entity,
            ..EditorCamera::default()
        };
    }
    let scene_camera = world.resource::<EditorDoc>().and_then(|d| {
        d.scene.entities.iter().find_map(|e| {
            let has_camera = e
                .components
                .iter()
                .any(|(n, _)| n == "Camera2d" || n == "Camera3d");
            has_camera.then(|| e.key.clone())
        })
    });
    load_prefabs(world, true);
    if opened {
        project::remember(world, &target);
    }
    if let Some(key) = scene_camera {
        frame_key(world, &key, true);
    }
    preview::rebuild(world);
    if opened {
        crate::autosave::offer(world);
    }
}

/// 저장하지 않은 변경(씬·코드)이 있으면 대화 상자로 묻고, 없으면 바로 이어서 한다.
pub(super) fn guarded(world: &mut World, next: super::Action) {
    let dirty = world.resource::<EditorDoc>().is_some_and(EditorDoc::dirty)
        || world
            .resource::<crate::code::CodeEditor>()
            .is_some_and(crate::code::CodeEditor::dirty);
    if dirty {
        if let Some(s) = world.resource_mut::<EditorState>() {
            s.dialog = Some(crate::Dialog::Unsaved(Box::new(next)));
        }
    } else {
        super::apply_one(world, next);
    }
}
