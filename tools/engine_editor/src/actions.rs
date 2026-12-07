//! 에디터 동작: UI와 `editor.*` 명령이 같은 [`Action`]을 쌓고 [`apply_actions`]가 처리한다.

use std::path::{Path, PathBuf};

use engine_ecs::World;
use engine_reflect::{Reflect, Value};
use engine_scene::prefab::{self, PrefabRef, PrefabUse};
use engine_scene::{PrefabLoader, SceneDoc, SceneEntityDoc};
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
    /// 선택 (`None` = 해제). 함께 선택도 지운다.
    Select(Option<String>),
    /// 여럿 선택 (첫 키가 주 선택).
    SelectMany(Vec<String>),
    /// 선택에 넣거나 뺀다 (Ctrl+클릭).
    ToggleSelect(String),
    /// 주 선택부터 이 키까지 계층 순서로 선택 (Shift+클릭).
    SelectRange(String),
    /// 선택 모두에 같은 편집: 주 선택 값을 바꾸고, 바뀐 필드만 그 컴포넌트가 있는 다른 선택에도 넣는다. Undo 한 칸.
    EditAll {
        /// Undo 이름.
        label: String,
        /// 주 선택 키 (값의 기준).
        key: String,
        /// 컴포넌트.
        name: String,
        /// 주 선택의 새 값 (저장 모양).
        value: Value,
        /// 같은 키의 연속 편집은 하나로 합침.
        gesture: Option<String>,
    },
    /// 패널 크기를 바꾸고 저장한다.
    SetLayout(crate::PanelLayout),
    /// 타일맵 칸을 칠한다 (`.` = 지움).
    PaintTiles {
        /// 타일맵 엔티티 키.
        key: String,
        /// 층 번호.
        layer: usize,
        /// 칸 (x, y).
        cells: Vec<(usize, usize)>,
        /// 범례 글자.
        symbol: char,
        /// 같은 붓질은 Undo 한 칸.
        gesture: Option<String>,
    },
    /// 되돌리기.
    Undo,
    /// 다시 하기.
    Redo,
    /// 저장 (`None` = 지금 경로).
    Save(Option<PathBuf>),
    /// 씬 열기.
    Open(PathBuf),
    /// 에셋을 뷰포트 가운데에 미리 보기 (효과 재생·시트 클립 재생, 빈 경로 = 끔). 문서는 그대로.
    PreviewAsset(String, Option<String>),
    /// 새 씬.
    New,
    /// 새 엔티티 (부모, 위치).
    CreateEntity {
        /// 부모 키.
        parent: Option<String>,
        /// 월드 위치.
        at: DVec3,
    },
    /// 선택한 엔티티들(자손 포함) 지우기. Undo 한 칸.
    DeleteSelected,
    /// 선택한 엔티티들(자손 포함) 복제. 복제본이 새 선택. Undo 한 칸.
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
    /// 엔티티(자손 포함)를 프리팹 파일로 만들고 그 자리를 인스턴스로 바꾼다.
    MakePrefab {
        /// 엔티티 키.
        key: String,
        /// 저장할 경로 (에셋 폴더 기준, `.prefab.ron`). `None`이면 `prefabs/<이름>.prefab.ron`.
        path: Option<String>,
    },
    /// 프리팹 인스턴스를 보통 엔티티로 푼다 (덮어쓴 값 반영, 안쪽 프리팹까지).
    UnpackPrefab {
        /// 인스턴스 키.
        key: String,
    },
    /// 프리팹 안 엔티티의 덮어쓰기를 지운다 (프리팹 값으로 되돌림).
    RevertOverride {
        /// 엔티티 키 (펼친 키).
        key: String,
        /// 컴포넌트 (`None` = 이 엔티티의 덮어쓰기 전부).
        component: Option<String>,
    },
    /// 프리팹 안 엔티티의 덮어쓰기를 프리팹 파일에 써 넣고 덮어쓰기를 지운다.
    ApplyOverride {
        /// 엔티티 키 (펼친 키).
        key: String,
        /// 컴포넌트 (`None` = 이 엔티티의 덮어쓰기 전부).
        component: Option<String>,
    },
    /// 프리팹 파일을 다시 읽는다 (밖에서 고쳤을 때).
    ReloadPrefabs,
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
        EditOp::SetParent { key, .. } | EditOp::RemoveEntity { key } if doc.is_part(&key) => {
            Err(format!(
                "`{key}`는 프리팹 안 엔티티라 옮기거나 지울 수 없습니다 (프리팹 파일을 열어 고치거나, 인스턴스를 풀기)"
            ))
        }
        other => Ok(other),
    }
}

fn prefab_refs(doc: &SceneDoc) -> Vec<PrefabRef> {
    doc.entities
        .iter()
        .filter_map(|e| e.prefab.as_ref().map(|p| p.source.clone()))
        .collect()
}

/// 문서가 가리키는 프리팹 파일(안쪽 프리팹까지)을 읽어 두고 펼친 모양을 다시 만든다. `force`면 다시 읽는다.
pub fn load_prefabs(world: &mut World, force: bool) {
    let Some(mut doc) = world.remove_resource::<EditorDoc>() else {
        return;
    };
    if force {
        doc.prefab_texts.clear();
    }
    if let Some(server) = world.resource::<engine_asset::AssetServer>() {
        doc.prefab_uids = server
            .index()
            .iter()
            .filter(|e| e.importer == "prefab")
            .map(|e| (e.uid.clone(), e.path.clone()))
            .collect();
    }
    let loader = world.resource::<PrefabLoader>().map(|l| l.0);
    let mut queue = prefab_refs(&doc.scene);
    let mut read_count = 0;
    while let (Some(source), Some(load)) = (queue.pop(), loader) {
        let path = source
            .uid
            .as_ref()
            .and_then(|u| doc.prefab_uids.get(u))
            .cloned()
            .unwrap_or_else(|| source.path.clone());
        if doc.prefab_texts.contains_key(&path) || read_count > 256 {
            continue;
        }
        read_count += 1;
        if let Ok(text) = load(world, &source) {
            if let Ok(inner) = SceneDoc::parse(&text) {
                queue.extend(prefab_refs(&inner));
            }
            doc.prefab_texts.insert(path, text);
        }
    }
    let had = doc.view_error.clone();
    doc.rebuild_view();
    let error = doc.view_error.clone();
    world.insert_resource(doc);
    if let (Some(e), Some(state)) = (error, world.resource_mut::<EditorState>())
        && had.as_ref() != Some(&e)
    {
        state.log(format!("프리팹 펼치기 실패: {e}"));
    }
}

fn ensure_prefabs(world: &mut World) {
    let missing = world.resource::<EditorDoc>().is_some_and(|d| {
        d.view_revision != Some(d.revision) || (d.view_error.is_some() && d.scene.has_prefabs())
    });
    if missing {
        load_prefabs(world, false);
    }
}

/// 동작 하나를 지금 처리한다 (명령이 결과를 바로 돌려줄 때).
pub fn apply_now(world: &mut World, action: Action) {
    apply_one(world, action);
}

fn apply_one(world: &mut World, action: Action) {
    let schema = world
        .resource::<EditorSchema>()
        .cloned()
        .unwrap_or_default();
    apply_action(world, &schema, action);
    ensure_prefabs(world);
}

#[expect(clippy::too_many_lines, reason = "동작 종류별 분기")]
fn apply_action(world: &mut World, schema: &EditorSchema, action: Action) {
    match action {
        Action::Edit { label, op, gesture } => {
            with_doc(world, |doc, history, state| {
                let op = match resolve_edit(doc, schema, op) {
                    Ok(op) => op,
                    Err(e) => {
                        state.log(format!("편집 실패 ({label}): {e}"));
                        return;
                    }
                };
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
                s.extra.clear();
                s.drag = None;
            }
        }
        Action::SelectMany(keys) => select_many(world, keys),
        Action::ToggleSelect(key) => toggle_select(world, key),
        Action::SelectRange(key) => select_range(world, &key),
        Action::EditAll {
            label,
            key,
            name,
            value,
            gesture,
        } => edit_all(world, schema, label, &key, &name, &value, gesture),
        Action::PaintTiles {
            key,
            layer,
            cells,
            symbol,
            gesture,
        } => paint_tiles(world, schema, &key, layer, &cells, symbol, gesture),
        Action::SetLayout(layout) => {
            if let Some(s) = world.resource_mut::<EditorState>() {
                s.layout = layout;
                s.force_layout = true;
            }
            project::write_settings(world);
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
        Action::PreviewAsset(path, clip) => {
            crate::preview::preview_asset(world, &path, clip.as_deref());
        }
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
                    ("Transform".to_owned(), transform_value(schema, at)),
                ],
                prefab: None,
            };
            edit(
                world,
                "엔티티 만들기",
                EditOp::InsertEntity { index, entity },
            );
            apply_one(world, Action::Select(Some(key)));
        }
        Action::DeleteSelected => delete_selected(world),
        Action::DuplicateSelected => duplicate_selected(world),
        Action::PlaceAsset {
            path,
            uid,
            importer,
            at,
        } => place_asset(world, schema, &path, &uid, &importer, at),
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
        Action::MakePrefab { key, path } => make_prefab(world, &key, path),
        Action::UnpackPrefab { key } => unpack_prefab(world, &key),
        Action::RevertOverride { key, component } => revert_override(world, &key, component),
        Action::ApplyOverride { key, component } => apply_override(world, &key, component),
        Action::ReloadPrefabs => {
            if let Some(server) = world.resource_mut::<engine_asset::AssetServer>() {
                server.rescan();
            }
            load_prefabs(world, true);
            preview::rebuild(world);
            if let Some(s) = world.resource_mut::<EditorState>() {
                s.log("프리팹을 다시 읽었습니다");
            }
        }
    }
}

/// 프리팹 안 엔티티면 로그를 남기고 `true`.
fn refuse_part(world: &mut World, key: &str, verb: &str) -> bool {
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

fn log(world: &mut World, line: impl Into<String>) {
    if let Some(s) = world.resource_mut::<EditorState>() {
        s.log(line);
    }
}

/// 새 프리팹 파일 경로: `prefabs/<이름>.prefab.ron` (겹치면 `_2`..).
fn new_prefab_path(assets: &Path, stem: &str) -> String {
    let free = |p: &str| !engine_platform::fs::exists(&assets.join(p));
    let first = format!("prefabs/{stem}{}", prefab::PREFAB_SUFFIX);
    if free(&first) {
        return first;
    }
    (2..10_000)
        .map(|n| format!("prefabs/{stem}_{n}{}", prefab::PREFAB_SUFFIX))
        .find(|p| free(p))
        .unwrap_or(first)
}

#[expect(
    clippy::too_many_lines,
    reason = "검사 → 파일 쓰기 → 색인 → 문서 연산을 순서대로 (중간 실패마다 로그)"
)]
fn make_prefab(world: &mut World, key: &str, path: Option<String>) {
    let assets = world
        .resource::<Project>()
        .map_or_default(|p| p.assets.clone());
    let Some(doc) = world.resource::<EditorDoc>() else {
        return;
    };
    let Some(root) = doc.raw_entity(key).cloned() else {
        let why = if doc.is_part(key) {
            "프리팹 안 엔티티입니다"
        } else {
            "엔티티가 없습니다"
        };
        log(world, format!("프리팹으로 만들기 실패: `{key}` {why}"));
        return;
    };
    let stem = slug(&display_name(&root));
    let path = path.unwrap_or_else(|| new_prefab_path(&assets, &stem));
    if !path.ends_with(prefab::PREFAB_SUFFIX) {
        log(
            world,
            format!(
                "프리팹 경로는 `{}`로 끝나야 합니다: {path}",
                prefab::PREFAB_SUFFIX
            ),
        );
        return;
    }
    let target = assets.join(&path);
    if engine_platform::fs::exists(&target) {
        log(world, format!("{path}가 이미 있습니다"));
        return;
    }
    let rename = |k: &str| match k.strip_prefix(key).and_then(|r| r.strip_prefix('/')) {
        _ if k == key => stem.clone(),
        Some(rest) => format!("{stem}/{rest}"),
        None => format!("{stem}/{k}"),
    };
    let mut keys = Vec::new();
    collect_raw_subtree(doc, key, &mut keys);
    let entities: Vec<SceneEntityDoc> = keys
        .iter()
        .filter_map(|k| doc.raw_entity(k))
        .map(|e| SceneEntityDoc {
            key: rename(&e.key),
            parent: if e.key == key {
                None
            } else {
                e.parent.as_deref().map(rename)
            },
            components: e.components.clone(),
            prefab: e.prefab.clone(),
        })
        .collect();
    let text = format!(
        "// 프리팹: 에디터에서 `{key}`로 만듦. 배치(인스턴스)는 바꾼 필드만 덮어쓴다.\n{}",
        SceneDoc { entities }.to_ron()
    );
    if let Err(e) = engine_platform::fs::write_output_file(&target, text.as_bytes()) {
        log(world, format!("프리팹 쓰기 실패 {}: {e}", target.display()));
        return;
    }
    let uid = world
        .resource_mut::<engine_asset::AssetServer>()
        .and_then(|server| {
            server.rescan();
            server.index().by_path(&path).map(|e| e.uid.clone())
        });
    let Some(doc) = world.resource_mut::<EditorDoc>() else {
        return;
    };
    doc.prefab_texts.insert(path.clone(), text);
    if let Some(uid) = &uid {
        doc.prefab_uids.insert(uid.clone(), path.clone());
    }
    let index = doc.index_of(key).unwrap_or(doc.scene.entities.len());
    let instance = SceneEntityDoc {
        key: key.to_owned(),
        parent: root.parent.clone(),
        components: Vec::new(),
        prefab: Some(PrefabUse::new(PrefabRef {
            uid,
            path: path.clone(),
        })),
    };
    let EditOp::Batch(mut ops) = doc.remove_subtree(key) else {
        return;
    };
    ops.push(EditOp::InsertEntity {
        index,
        entity: instance,
    });
    edit(
        world,
        &format!("`{key}` → 프리팹 {path}"),
        EditOp::Batch(ops),
    );
    log(
        world,
        format!("프리팹 만듦: {path} (Undo는 씬만 되돌린다 — 파일은 남음)"),
    );
    project::scan_scenes(world);
}

/// 파일 문서의 엔티티와 자손 키 (프리팹 안 엔티티를 부모로 둔 것 포함), 부모가 먼저.
fn collect_raw_subtree(doc: &EditorDoc, key: &str, out: &mut Vec<String>) {
    if out.iter().any(|k| k == key) || out.len() > 100_000 {
        return;
    }
    if doc.raw_entity(key).is_some() {
        out.push(key.to_owned());
    }
    for child in doc.children(key) {
        collect_raw_subtree(doc, &child, out);
    }
}

fn unpack_prefab(world: &mut World, key: &str) {
    let Some(doc) = world.resource::<EditorDoc>() else {
        return;
    };
    let Some(raw) = doc.raw_entity(key).filter(|e| e.prefab.is_some()).cloned() else {
        log(world, format!("`{key}`는 프리팹 인스턴스가 아닙니다"));
        return;
    };
    let Some(index) = doc.index_of(key) else {
        return;
    };
    let parts: Vec<SceneEntityDoc> = doc
        .view
        .doc
        .entities
        .iter()
        .zip(&doc.view.links)
        .filter(|(_, l)| l.as_ref().is_some_and(|l| l.instance == key))
        .map(|(e, _)| e.clone())
        .collect();
    let Some(root) = parts.iter().find(|e| e.key == key).cloned() else {
        log(
            world,
            format!("`{key}`를 펼칠 수 없습니다 (프리팹 파일 확인)"),
        );
        return;
    };
    let mut ops = vec![EditOp::ReplaceEntity {
        entity: SceneEntityDoc {
            parent: raw.parent.clone(),
            prefab: None,
            ..root
        },
    }];
    for (i, part) in parts.into_iter().filter(|e| e.key != key).enumerate() {
        ops.push(EditOp::InsertEntity {
            index: index + 1 + i,
            entity: part,
        });
    }
    edit(world, &format!("`{key}` 프리팹 풀기"), EditOp::Batch(ops));
}

fn revert_override(world: &mut World, key: &str, component: Option<String>) {
    let Some(doc) = world.resource::<EditorDoc>() else {
        return;
    };
    let Some(link) = doc.link(key).cloned() else {
        log(world, format!("`{key}`는 프리팹에서 온 엔티티가 아닙니다"));
        return;
    };
    let names = match component {
        // 하나를 지정하면 덮어썼는지 묻지 않고 지운다 (뺀 컴포넌트 되살리기 포함).
        Some(name) => vec![name],
        None => overridden_names(doc, key, None),
    };
    if names.is_empty() {
        log(world, format!("`{key}`에 되돌릴 덮어쓰기가 없습니다"));
        return;
    }
    let ops = names
        .iter()
        .map(|name| EditOp::SetPrefabOverride {
            instance: link.instance.clone(),
            local: link.local.clone(),
            name: name.clone(),
            value: None,
            removed: false,
        })
        .collect();
    edit(
        world,
        &format!("{key} 프리팹 값으로 ({})", names.join(", ")),
        EditOp::Batch(ops),
    );
}

/// 덮어쓴 컴포넌트 이름 (`component`가 있으면 그것만, 덮어썼는지 확인).
fn overridden_names(doc: &EditorDoc, key: &str, component: Option<String>) -> Vec<String> {
    let mut names: Vec<String> = component.map_or_else(
        || {
            let mut names: Vec<String> = doc
                .entity(key)
                .map_or_default(|e| e.components.iter().map(|(n, _)| n.clone()).collect());
            names.extend(doc.removed_components(key));
            names
        },
        |name| vec![name],
    );
    names.retain(|n| doc.is_overridden(key, n));
    names
}

/// 프리팹에 적용: 프리팹 파일의 그 엔티티 컴포넌트를 지금 보이는 값으로 바꿔 쓰고 인스턴스 덮어쓰기를 지운다.
/// Undo는 덮어쓰기만 되살리고 프리팹 파일은 되돌리지 않는다.
fn apply_override(world: &mut World, key: &str, component: Option<String>) {
    let assets = world
        .resource::<Project>()
        .map_or_default(|p| p.assets.clone());
    let Some(doc) = world.resource::<EditorDoc>() else {
        return;
    };
    let Some(link) = doc.link(key).cloned() else {
        log(world, format!("`{key}`는 프리팹에서 온 엔티티가 아닙니다"));
        return;
    };
    let names = overridden_names(doc, key, component);
    if names.is_empty() {
        log(world, format!("`{key}`에 적용할 덮어쓰기가 없습니다"));
        return;
    }
    let Some(source) = doc
        .raw_entity(&link.instance)
        .and_then(|e| e.prefab.as_ref())
        .map(|p| p.source.clone())
    else {
        return;
    };
    let path = source
        .uid
        .as_ref()
        .and_then(|u| doc.prefab_uids.get(u))
        .cloned()
        .unwrap_or_else(|| source.path.clone());
    let Some(text) = doc.prefab_texts.get(&path).cloned() else {
        log(world, format!("프리팹 {path}를 읽지 못했습니다"));
        return;
    };
    let shown = doc.entity(key).cloned();
    let result = SceneDoc::parse(&text)
        .map_err(|e| e.to_string())
        .and_then(|before| {
            let root = prefab::prefab_root(&before, &path)
                .map_err(|e| e.to_string())?
                .key
                .clone();
            let target = if link.local.is_empty() {
                root
            } else {
                format!("{root}/{}", link.local)
            };
            let mut after = before.clone();
            let Some(entity) = after.entities.iter_mut().find(|e| e.key == target) else {
                return Err(format!(
                    "`{target}`가 {path}에 직접 있지 않습니다 (안쪽 프리팹의 엔티티는 그 프리팹을 열어 고치세요)"
                ));
            };
            for name in &names {
                let value = shown
                    .as_ref()
                    .and_then(|e| e.components.iter().find(|(n, _)| n == name))
                    .map(|(_, v)| v.clone());
                entity.components.retain(|(n, _)| n != name);
                if let Some(value) = value {
                    entity.components.push((name.clone(), value));
                }
            }
            entity.components.sort_by(|a, b| a.0.cmp(&b.0));
            Ok(crate::text::render_preserving(&text, &before, &after))
        });
    let new_text = match result {
        Ok(t) => t,
        Err(e) => {
            log(world, format!("프리팹에 적용 실패: {e}"));
            return;
        }
    };
    let file = assets.join(&path);
    if let Err(e) = engine_platform::fs::write_output_file(&file, new_text.as_bytes()) {
        log(world, format!("프리팹 쓰기 실패 {}: {e}", file.display()));
        return;
    }
    if let Some(doc) = world.resource_mut::<EditorDoc>() {
        doc.prefab_texts.insert(path.clone(), new_text);
    }
    let ops = names
        .iter()
        .map(|name| EditOp::SetPrefabOverride {
            instance: link.instance.clone(),
            local: link.local.clone(),
            name: name.clone(),
            value: None,
            removed: false,
        })
        .collect();
    edit(
        world,
        &format!("{key} 프리팹에 적용 ({}) → {path}", names.join(", ")),
        EditOp::Batch(ops),
    );
    preview::rebuild(world);
}

fn drop_missing_selection(world: &mut World) {
    let (missing, gone) = match (
        world.resource::<EditorState>(),
        world.resource::<EditorDoc>(),
    ) {
        (Some(s), Some(d)) => (
            s.selected.as_ref().is_some_and(|k| d.entity(k).is_none()),
            s.extra
                .iter()
                .filter(|k| d.entity(k).is_none())
                .cloned()
                .collect::<Vec<_>>(),
        ),
        _ => (false, Vec::new()),
    };
    if let Some(s) = world.resource_mut::<EditorState>() {
        s.extra.retain(|k| !gone.contains(k));
        if missing {
            s.selected = if s.extra.is_empty() {
                None
            } else {
                Some(s.extra.remove(0))
            };
        }
    }
}

fn select_many(world: &mut World, keys: Vec<String>) {
    let mut unique: Vec<String> = Vec::new();
    for k in keys {
        if !unique.contains(&k) {
            unique.push(k);
        }
    }
    if let Some(s) = world.resource_mut::<EditorState>() {
        let mut keys = unique.into_iter();
        s.selected = keys.next();
        s.extra = keys.collect();
        s.drag = None;
    }
}

fn toggle_select(world: &mut World, key: String) {
    let Some(s) = world.resource_mut::<EditorState>() else {
        return;
    };
    s.drag = None;
    if s.selected.is_none() {
        s.selected = Some(key);
    } else if s.selected.as_deref() == Some(key.as_str()) {
        s.selected = if s.extra.is_empty() {
            None
        } else {
            Some(s.extra.remove(0))
        };
    } else if s.extra.contains(&key) {
        s.extra.retain(|k| *k != key);
    } else {
        s.extra.push(key);
    }
}

fn select_range(world: &mut World, key: &str) {
    let order: Vec<String> = world
        .resource::<EditorDoc>()
        .map_or_default(|d| d.shown().entities.iter().map(|e| e.key.clone()).collect());
    let Some(primary) = world
        .resource::<EditorState>()
        .and_then(|s| s.selected.clone())
    else {
        apply_one(world, Action::Select(Some(key.to_owned())));
        return;
    };
    let (Some(a), Some(b)) = (
        order.iter().position(|k| *k == primary),
        order.iter().position(|k| k == key),
    ) else {
        return;
    };
    let (from, to) = (a.min(b), a.max(b));
    let mut keys = vec![primary.clone()];
    keys.extend(order[from..=to].iter().filter(|k| **k != primary).cloned());
    select_many(world, keys);
}

/// 선택 중 자기 조상이 함께 선택된 것은 뺀다 (조상과 함께 지워지고 복제되므로).
fn selection_roots(world: &World) -> Vec<String> {
    let (Some(state), Some(doc)) = (
        world.resource::<EditorState>(),
        world.resource::<EditorDoc>(),
    ) else {
        return Vec::new();
    };
    let keys = state.selection();
    keys.iter()
        .filter(|k| !keys.iter().any(|a| a != *k && doc.is_ancestor(a, k)))
        .cloned()
        .collect()
}

fn delete_selected(world: &mut World) {
    let mut keys = selection_roots(world);
    keys.retain(|k| !refuse_part(world, k, "지울"));
    let Some(doc) = world.resource::<EditorDoc>() else {
        return;
    };
    if keys.is_empty() {
        return;
    }
    let op = EditOp::Batch(keys.iter().map(|k| doc.remove_subtree(k)).collect());
    let label = match keys.as_slice() {
        [one] => format!("`{one}` 지우기"),
        [first, rest @ ..] => format!("`{first}` 외 {}개 지우기", rest.len()),
        [] => return,
    };
    edit(world, &label, op);
    apply_one(world, Action::Select(None));
}

fn duplicate_selected(world: &mut World) {
    let mut keys = selection_roots(world);
    keys.retain(|k| !refuse_part(world, k, "복제할"));
    let Some(doc) = world.resource::<EditorDoc>() else {
        return;
    };
    let mut scratch = doc.clone();
    let mut ops = Vec::new();
    let mut copies = Vec::new();
    for key in &keys {
        let Some((op, copy)) = scratch.duplicate_subtree(key) else {
            continue;
        };
        if scratch.apply(op.clone()).is_err() {
            continue;
        }
        ops.push(op);
        copies.push(copy);
    }
    let label = match keys.as_slice() {
        [one] => format!("`{one}` 복제"),
        [first, rest @ ..] => format!("`{first}` 외 {}개 복제", rest.len()),
        [] => return,
    };
    edit(world, &label, EditOp::Batch(ops));
    select_many(world, copies);
}

/// 다중 편집: 주 선택의 새 값과 지금 값의 차이(바꾼 필드)를 다른 선택에도 같은 값으로 얹는다.
fn edit_all(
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

fn place_asset(
    world: &mut World,
    schema: &EditorSchema,
    path: &str,
    uid: &str,
    importer: &str,
    at: DVec3,
) {
    let asset = Value::Struct(vec![
        ("uid".to_owned(), Value::String(uid.to_owned())),
        ("path".to_owned(), Value::String(path.to_owned())),
    ]);
    if importer == "prefab" {
        place_prefab(world, path, uid, at);
        return;
    }
    let zero = Value::Struct(vec![
        ("x".to_owned(), Value::F64(0.0)),
        ("y".to_owned(), Value::F64(0.0)),
    ]);
    let placed: Vec<(String, Value)> = match importer {
        "image" => {
            let partial =
                Value::Struct(vec![("image".to_owned(), asset), ("size".to_owned(), zero)]);
            vec![("Sprite".to_owned(), schema.stored("Sprite", &partial))]
        }
        "gltf" => vec![(
            "GltfScene".to_owned(),
            Value::Struct(vec![("asset".to_owned(), asset)]),
        )],
        "particle" => vec![(
            "ParticleEmitter".to_owned(),
            schema.stored(
                "ParticleEmitter",
                &Value::Struct(vec![("effect".to_owned(), asset)]),
            ),
        )],
        "sheet" => match sheet_components(world, schema, uid, asset, zero) {
            Ok(components) => components,
            Err(error) => {
                if let Some(s) = world.resource_mut::<EditorState>() {
                    s.log(format!("`{path}` 놓기 실패: {error}"));
                }
                return;
            }
        },
        other => {
            if let Some(s) = world.resource_mut::<EditorState>() {
                s.log(format!(
                    "`{path}` ({other})는 장면에 놓을 수 없습니다 (이미지·시트·파티클·glTF만)"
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
                ("Transform".to_owned(), transform_value(schema, at)),
            ];
            c.extend(placed);
            c.sort_by(|a, b| a.0.cmp(&b.0));
            c
        },
        prefab: None,
    };
    edit(
        world,
        &format!("`{path}` 놓기"),
        EditOp::InsertEntity { index, entity },
    );
    apply_one(world, Action::Select(Some(key)));
}

/// 문서의 타일맵 칸을 칠한다.
fn paint_tiles(
    world: &mut World,
    schema: &EditorSchema,
    key: &str,
    layer: usize,
    cells: &[(usize, usize)],
    symbol: char,
    gesture: Option<String>,
) {
    let result = (|| {
        let doc = world.resource::<EditorDoc>().ok_or("문서가 없습니다")?;
        let stored = doc
            .component(key, "Tilemap")
            .ok_or_else(|| format!("`{key}`에 Tilemap이 없습니다"))?;
        let mut map = engine::tilemap::Tilemap::from_value(&schema.filled("Tilemap", stored))
            .map_err(|e| e.to_string())?;
        for &(x, y) in cells {
            map.set_tile(layer, x, y, symbol)?;
        }
        Ok::<Value, String>(schema.stored("Tilemap", &map.to_value()))
    })();
    match result {
        Ok(value) => apply_one(
            world,
            Action::Edit {
                label: format!("{key} 타일 칠하기"),
                op: EditOp::SetComponent {
                    key: key.to_owned(),
                    name: "Tilemap".to_owned(),
                    value: Some(value),
                },
                gesture,
            },
        ),
        Err(error) => {
            if let Some(s) = world.resource_mut::<EditorState>() {
                s.log(format!("타일 칠하기 실패: {error}"));
            }
        }
    }
}

/// 시트를 놓을 때의 컴포넌트: 첫 클립을 재생하는 `SpriteAnimator` + 첫 프레임 `Sprite`.
fn sheet_components(
    world: &mut World,
    schema: &EditorSchema,
    uid: &str,
    asset: Value,
    zero: Value,
) -> Result<Vec<(String, Value)>, String> {
    let server = world
        .resource_mut::<engine_asset::AssetServer>()
        .ok_or("AssetServer가 없습니다")?;
    let text = server.read_text(engine_asset::AssetId::from_uid(uid))?;
    let sheet = engine::anim::SpriteSheet::parse(&text)?;
    let clip = sheet
        .clips
        .first()
        .map_or_else(String::new, |c| c.name.clone());
    let first = sheet
        .clip(&clip)
        .and_then(|c| sheet.frames().get(c.frames[0] as usize))
        .copied()
        .unwrap_or_default();
    let image = sheet.image.to_value();
    let rect = Value::Struct(vec![
        ("x".to_owned(), Value::F64(f64::from(first.x))),
        ("y".to_owned(), Value::F64(f64::from(first.y))),
        ("w".to_owned(), Value::F64(f64::from(first.w))),
        ("h".to_owned(), Value::F64(f64::from(first.h))),
    ]);
    let sprite = Value::Struct(vec![
        ("image".to_owned(), image),
        ("size".to_owned(), zero),
        ("rect".to_owned(), rect),
    ]);
    let animator = Value::Struct(vec![
        ("sheet".to_owned(), asset),
        ("clip".to_owned(), Value::String(clip)),
    ]);
    Ok(vec![
        ("Sprite".to_owned(), schema.stored("Sprite", &sprite)),
        (
            "SpriteAnimator".to_owned(),
            schema.stored("SpriteAnimator", &animator),
        ),
    ])
}

/// 프리팹 인스턴스를 놓는다: 위치만 덮어쓴다 (2D는 x·y만).
fn place_prefab(world: &mut World, path: &str, uid: &str, at: DVec3) {
    let three_d = world
        .resource::<EditorCamera>()
        .is_some_and(|c| c.mode == ViewMode::ThreeD);
    let mut axes = vec![
        ("x".to_owned(), Value::F64(at.x)),
        ("y".to_owned(), Value::F64(at.y)),
    ];
    if three_d {
        axes.push(("z".to_owned(), Value::F64(at.z)));
    }
    let stem = path
        .rsplit('/')
        .next()
        .and_then(|f| f.strip_suffix(prefab::PREFAB_SUFFIX))
        .unwrap_or("prefab")
        .to_owned();
    let Some(doc) = world.resource::<EditorDoc>() else {
        return;
    };
    let key = doc.unique_key(&slug(&stem));
    let index = doc.scene.entities.len();
    let entity = SceneEntityDoc {
        key: key.clone(),
        parent: None,
        components: vec![(
            "Transform".to_owned(),
            Value::Struct(vec![("translation".to_owned(), Value::Struct(axes))]),
        )],
        prefab: Some(PrefabUse::new(PrefabRef {
            uid: (!uid.is_empty()).then(|| uid.to_owned()),
            path: path.to_owned(),
        })),
    };
    edit(
        world,
        &format!("`{path}` 놓기"),
        EditOp::InsertEntity { index, entity },
    );
    load_prefabs(world, false);
    apply_one(world, Action::Select(Some(key)));
}

fn save(world: &mut World, path: Option<PathBuf>) {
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
            .and_then(|p| p.entities.get(&key).copied());
        let result = entity.map_or_else(
            || Err("미리 보기에 없음".to_owned()),
            |e| engine_terrain::save(world, e),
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
    let global = world
        .resource::<preview::Preview>()
        .and_then(|p| p.entities.get(key).copied())
        .and_then(|e| world.get::<engine_transform::GlobalTransform>(e).copied());
    let position = global.map_or(transform.translation, |g| g.translation);
    let rotation = global.map_or(transform.rotation, |g| g.rotation);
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
