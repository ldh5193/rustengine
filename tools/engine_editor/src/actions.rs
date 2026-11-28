//! 에디터 동작. UI(사람)와 `editor.*` 명령(AI)이 같은 [`Action`]을 쌓고, [`apply_actions`]가 한곳에서 처리한다
//! (설계 §5: 사람 UI와 AI가 같은 경로).

use std::path::{Path, PathBuf};

use engine_ecs::World;
use engine_reflect::{Reflect, Value};
use engine_scene::{SceneDoc, SceneEntityDoc};
use engine_transform::Transform;
use glam::DVec3;

use crate::doc::{EditOp, EditorDoc, History};
use crate::project::{self, Project};
use crate::schema::EditorSchema;
use crate::viewport::{EditorCamera, ViewMode};
use crate::{EditorState, play, preview};

/// 에디터 동작 하나.
#[derive(Debug, Clone)]
pub enum Action {
    /// 문서 편집 (Undo 한 칸).
    Edit {
        /// Undo 목록에 보일 이름.
        label: String,
        /// 연산.
        op: EditOp,
        /// 같은 키의 연속 편집은 하나로 합침 (드래그·타이핑).
        gesture: Option<String>,
    },
    /// 진행 중인 손동작 끝.
    EndGesture,
    /// 선택 (`None` = 해제).
    Select(Option<String>),
    /// 되돌리기.
    Undo,
    /// 다시 하기.
    Redo,
    /// 저장 (`None` = 지금 경로).
    Save(Option<PathBuf>),
    /// 씬 열기.
    Open(PathBuf),
    /// 새 씬.
    New,
    /// 새 엔티티 (부모, 위치).
    CreateEntity {
        /// 부모 키.
        parent: Option<String>,
        /// 월드 위치.
        at: DVec3,
    },
    /// 선택한 엔티티(자손 포함) 지우기.
    DeleteSelected,
    /// 선택한 엔티티(자손 포함) 복제.
    DuplicateSelected,
    /// 에셋을 장면에 놓기 (에셋 폴더 기준 경로, UID, 임포터, 위치).
    PlaceAsset {
        /// 경로.
        path: String,
        /// UID.
        uid: String,
        /// 임포터 (`image`, `gltf`).
        importer: String,
        /// 월드 위치.
        at: DVec3,
    },
    /// 선택한 것으로 카메라 맞추기.
    FrameSelected,
    /// 보기 방식 바꾸기.
    SetMode(ViewMode),
    /// Play.
    Play,
    /// Stop.
    Stop,
    /// 실행 중인 게임 일시정지 ↔ 재개.
    TogglePause,
    /// 실행 중인 게임 한 프레임.
    Step,
}

/// 쌓인 동작.
#[derive(Debug, Default)]
pub struct PendingActions(pub Vec<Action>);

/// 동작을 쌓는다 (다음 [`apply_actions`]에서 처리).
pub fn push(world: &mut World, action: Action) {
    if let Some(pending) = world.resource_mut::<PendingActions>() {
        pending.0.push(action);
    }
}

/// 이름 칸 값 (`Name("..")`).
#[must_use]
pub fn name_value(name: &str) -> Value {
    Name(name.to_owned()).to_value()
}

use engine_ecs::Name;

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

fn transform_value(schema: &EditorSchema, at: DVec3) -> Value {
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

/// 이번 프레임에 쌓인 동작을 처리한다 (`Update`, 독점 시스템).
pub fn apply_actions(world: &mut World) {
    let actions = world
        .resource_mut::<PendingActions>()
        .map_or_default(|p| std::mem::take(&mut p.0));
    for action in actions {
        apply_one(world, action);
    }
}

fn with_doc<R>(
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

fn edit(world: &mut World, label: &str, op: EditOp) {
    with_doc(world, |doc, history, state| {
        if let Err(e) = history.apply(doc, label, op) {
            state.log(format!("편집 실패 ({label}): {e}"));
        }
    });
}

/// 동작 하나를 지금 처리한다 (명령이 결과를 바로 돌려줄 때).
pub fn apply_now(world: &mut World, action: Action) {
    apply_one(world, action);
}

#[expect(clippy::too_many_lines, reason = "동작 종류별 분기")]
fn apply_one(world: &mut World, action: Action) {
    let schema = world
        .resource::<EditorSchema>()
        .cloned()
        .unwrap_or_default();
    match action {
        Action::Edit { label, op, gesture } => {
            with_doc(world, |doc, history, state| {
                let result = match &gesture {
                    Some(g) => history.apply_gesture(doc, &label, g, op),
                    None => history.apply(doc, &label, op),
                };
                if let Err(e) = result {
                    state.log(format!("편집 실패 ({label}): {e}"));
                }
            });
        }
        Action::EndGesture => {
            if let Some(h) = world.resource_mut::<History>() {
                h.end_gesture();
            }
        }
        Action::Select(key) => {
            if let Some(s) = world.resource_mut::<EditorState>() {
                s.selected = key;
                s.drag = None;
            }
        }
        Action::Undo => {
            with_doc(world, |doc, history, state| match history.undo(doc) {
                Some(label) => state.log(format!("되돌림: {label}")),
                None => state.log("되돌릴 것이 없습니다"),
            });
            drop_missing_selection(world);
        }
        Action::Redo => {
            with_doc(world, |doc, history, state| match history.redo(doc) {
                Some(label) => state.log(format!("다시 함: {label}")),
                None => state.log("다시 할 것이 없습니다"),
            });
            drop_missing_selection(world);
        }
        Action::Save(path) => save(world, path),
        Action::Open(path) => open(world, &path),
        Action::New => {
            with_doc(world, |doc, history, state| {
                *doc = EditorDoc::default();
                history.clear();
                state.selected = None;
                state.log("새 씬");
            });
        }
        Action::CreateEntity { parent, at } => {
            let Some(doc) = world.resource::<EditorDoc>() else {
                return;
            };
            let key = doc.unique_key("entity");
            let index = doc.scene.entities.len();
            let entity = SceneEntityDoc {
                key: key.clone(),
                parent,
                components: vec![
                    ("Name".to_owned(), name_value(&key)),
                    ("Transform".to_owned(), transform_value(&schema, at)),
                ],
            };
            edit(
                world,
                "엔티티 만들기",
                EditOp::InsertEntity { index, entity },
            );
            apply_one(world, Action::Select(Some(key)));
        }
        Action::DeleteSelected => {
            let Some(key) = world
                .resource::<EditorState>()
                .and_then(|s| s.selected.clone())
            else {
                return;
            };
            let Some(op) = world
                .resource::<EditorDoc>()
                .map(|d| d.remove_subtree(&key))
            else {
                return;
            };
            edit(world, &format!("`{key}` 지우기"), op);
            apply_one(world, Action::Select(None));
        }
        Action::DuplicateSelected => {
            let Some(key) = world
                .resource::<EditorState>()
                .and_then(|s| s.selected.clone())
            else {
                return;
            };
            let Some((op, copy)) = world
                .resource::<EditorDoc>()
                .and_then(|d| d.duplicate_subtree(&key))
            else {
                return;
            };
            edit(world, &format!("`{key}` 복제"), op);
            apply_one(world, Action::Select(Some(copy)));
        }
        Action::PlaceAsset {
            path,
            uid,
            importer,
            at,
        } => place_asset(world, &schema, &path, &uid, &importer, at),
        Action::FrameSelected => frame_selected(world),
        Action::SetMode(mode) => {
            if let Some(c) = world.resource_mut::<EditorCamera>() {
                c.mode = mode;
            }
        }
        Action::Play => play::start(world),
        Action::Stop => play::stop(world),
        Action::TogglePause => play::toggle_pause(world),
        Action::Step => play::step(world),
    }
}

fn drop_missing_selection(world: &mut World) {
    let missing = match (
        world.resource::<EditorState>(),
        world.resource::<EditorDoc>(),
    ) {
        (Some(s), Some(d)) => s.selected.as_ref().is_some_and(|k| d.entity(k).is_none()),
        _ => false,
    };
    if missing && let Some(s) = world.resource_mut::<EditorState>() {
        s.selected = None;
    }
}

fn place_asset(
    world: &mut World,
    schema: &EditorSchema,
    path: &str,
    uid: &str,
    importer: &str,
    at: DVec3,
) {
    // 파일에 손으로 쓰는 모양 그대로: `(uid: "..", path: "..")` (Option의 Some은 생략)
    let asset = Value::Struct(vec![
        ("uid".to_owned(), Value::String(uid.to_owned())),
        ("path".to_owned(), Value::String(path.to_owned())),
    ]);
    let (component, value) = match importer {
        "image" => {
            // 크기 0 = 이미지 크기 그대로 (`Sprite::image`와 같음)
            let zero = Value::Struct(vec![
                ("x".to_owned(), Value::F64(0.0)),
                ("y".to_owned(), Value::F64(0.0)),
            ]);
            let partial =
                Value::Struct(vec![("image".to_owned(), asset), ("size".to_owned(), zero)]);
            ("Sprite", schema.stored("Sprite", &partial))
        }
        "gltf" => (
            "GltfScene",
            Value::Struct(vec![("asset".to_owned(), asset)]),
        ),
        other => {
            if let Some(s) = world.resource_mut::<EditorState>() {
                s.log(format!(
                    "`{path}` ({other})는 장면에 놓을 수 없습니다 (이미지·glTF만)"
                ));
            }
            return;
        }
    };
    let stem = Path::new(path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("asset")
        .split('.')
        .next()
        .unwrap_or("asset")
        .to_owned();
    let Some(doc) = world.resource::<EditorDoc>() else {
        return;
    };
    let key = doc.unique_key(&slug(&stem));
    let index = doc.scene.entities.len();
    let entity = SceneEntityDoc {
        key: key.clone(),
        parent: None,
        components: {
            let mut c = vec![
                ("Name".to_owned(), name_value(&stem)),
                (component.to_owned(), value),
                ("Transform".to_owned(), transform_value(schema, at)),
            ];
            c.sort_by(|a, b| a.0.cmp(&b.0));
            c
        },
    };
    edit(
        world,
        &format!("`{path}` 놓기"),
        EditOp::InsertEntity { index, entity },
    );
    apply_one(world, Action::Select(Some(key)));
}

fn save(world: &mut World, path: Option<PathBuf>) {
    let root = world
        .resource::<Project>()
        .map_or_default(|p| p.assets.clone());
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
            }
            Err(e) => state.log(format!("저장 실패 {}: {e}", target.display())),
        }
    });
    project::scan_scenes(world);
}

fn open(world: &mut World, path: &Path) {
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
            };
            history.clear();
            state.selected = None;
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
    // 씬 카메라가 있으면 그 자리에서 시작
    let scene_camera = world.resource::<EditorDoc>().and_then(|d| {
        d.scene.entities.iter().find_map(|e| {
            let has_camera = e
                .components
                .iter()
                .any(|(n, _)| n == "Camera2d" || n == "Camera3d");
            has_camera.then(|| e.key.clone())
        })
    });
    if let Some(key) = scene_camera {
        frame_key(world, &key, true);
    }
    preview::rebuild(world);
}

fn frame_selected(world: &mut World) {
    let Some(key) = world
        .resource::<EditorState>()
        .and_then(|s| s.selected.clone())
    else {
        return;
    };
    frame_key(world, &key, false);
}

/// 카메라를 엔티티로. `from_scene_camera`면 씬 카메라 자리·방향에서 본다.
fn frame_key(world: &mut World, key: &str, from_scene_camera: bool) {
    let schema = world
        .resource::<EditorSchema>()
        .cloned()
        .unwrap_or_default();
    let Some(doc) = world.resource::<EditorDoc>() else {
        return;
    };
    let transform = doc
        .component(key, "Transform")
        .map(|v| schema.filled("Transform", v))
        .and_then(|v| Transform::from_value(&v).ok())
        .unwrap_or_default();
    // 부모가 있으면 미리 보기의 월드 위치를 쓴다
    let global = world
        .resource::<preview::Preview>()
        .and_then(|p| p.entities.get(key).copied())
        .and_then(|e| world.get::<engine_transform::GlobalTransform>(e).copied());
    let position = global.map_or(transform.translation, |g| g.translation);
    let rotation = global.map_or(transform.rotation, |g| g.rotation);
    // 씬 2D 카메라의 배율 (게임 화면과 같은 크기로 보이게)
    let scene_zoom = world
        .resource::<EditorDoc>()
        .and_then(|d| d.component(key, "Camera2d"))
        .map(|v| schema.filled("Camera2d", v))
        .and_then(|v| match v.field("zoom") {
            Some(engine_reflect::Value::F64(z)) => Some(*z),
            Some(engine_reflect::Value::F32(z)) => Some(f64::from(*z)),
            _ => None,
        });
    let Some(camera) = world.resource_mut::<EditorCamera>() else {
        return;
    };
    match camera.mode {
        ViewMode::TwoD => {
            camera.center = glam::DVec2::new(position.x, position.y);
            if from_scene_camera && let Some(zoom) = scene_zoom {
                #[expect(clippy::cast_possible_truncation, reason = "배율은 f32")]
                let zoom = zoom as f32;
                camera.zoom = zoom.clamp(0.02, 64.0);
            }
        }
        ViewMode::ThreeD => {
            if from_scene_camera {
                let forward = rotation * glam::Vec3::NEG_Z;
                camera.distance = 10.0;
                camera.target = position + forward.as_dvec3() * 10.0;
                let (yaw, pitch, _) = rotation.to_euler(glam::EulerRot::YXZ);
                camera.yaw = yaw;
                camera.pitch = pitch;
            } else {
                camera.target = position;
                camera.distance = camera.distance.clamp(2.0, 30.0);
            }
        }
    }
}
