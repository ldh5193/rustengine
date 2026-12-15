//! 엔티티 동작: 만들기, 지우기, 복제, 에셋·프리팹 놓기.

use std::path::Path;

use engine_ecs::World;
use engine_reflect::{Reflect, Value};
use engine_scene::SceneEntityDoc;
use engine_scene::prefab::{self, PrefabRef, PrefabUse};
use glam::DVec3;

use super::common::{edit, name_value, refuse_part, slug, transform_value};
use super::prefabs::load_prefabs;
use super::selection::{select_many, selection_roots};
use super::{Action, apply_one};
use crate::EditorState;
use crate::doc::{EditOp, EditorDoc};
use crate::schema::EditorSchema;
use crate::viewport::{EditorCamera, ViewMode};

/// `Name`과 `Transform`만 있는 엔티티를 만들고 고른다.
pub(super) fn create_entity(
    world: &mut World,
    schema: &EditorSchema,
    parent: Option<String>,
    at: DVec3,
) {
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

/// 선택한 엔티티들을 자손과 함께 지운다.
pub(super) fn delete_selected(world: &mut World) {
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

/// 선택한 엔티티들을 자손과 함께 복제하고 복제본을 고른다.
pub(super) fn duplicate_selected(world: &mut World) {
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

/// 에셋 종류에 맞는 컴포넌트를 가진 엔티티를 놓고 고른다.
pub(super) fn place_asset(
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
    let text = server
        .read_text(engine_asset::AssetId::from_uid(uid))
        .map_err(|e| e.to_string())?;
    let sheet = engine::anim::SpriteSheet::parse(&text).map_err(|e| e.to_string())?;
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

/// 엔티티 키를 바꾸고 선택·접힘 상태를 새 키로 옮긴다.
pub(super) fn rename(world: &mut World, key: &str, to: &str) {
    let to = to.trim();
    if to.is_empty() || to == key || refuse_part(world, key, "키를 바꿀") {
        return;
    }
    edit(
        world,
        &format!("`{key}` → `{to}` 키 바꾸기"),
        EditOp::RenameEntity {
            key: key.to_owned(),
            to: to.to_owned(),
        },
    );
    let renamed = world
        .resource::<EditorDoc>()
        .is_some_and(|d| d.entity(key).is_none() && d.entity(to).is_some());
    if renamed && let Some(s) = world.resource_mut::<EditorState>() {
        if s.selected.as_deref() == Some(key) {
            s.selected = Some(to.to_owned());
        }
        for extra in &mut s.extra {
            if extra == key {
                to.clone_into(extra);
            }
        }
        if s.collapsed.remove(key) {
            s.collapsed.insert(to.to_owned());
        }
    }
}

/// 엔티티들의 부모를 한 번에 바꾼다 (자기 자신 아래로는 옮기지 않는다).
pub(super) fn reparent(world: &mut World, keys: &[String], parent: Option<String>) {
    let ops: Vec<EditOp> = keys
        .iter()
        .filter(|k| parent.as_ref() != Some(*k))
        .map(|k| EditOp::SetParent {
            key: k.clone(),
            parent: parent.clone(),
        })
        .collect();
    let place = parent
        .as_deref()
        .map_or_else(|| "최상위로".to_owned(), |p| format!("`{p}` 아래로"));
    let label = match keys {
        [] => return,
        [one] => format!("`{one}` {place}"),
        [first, rest @ ..] => format!("`{first}` 외 {}개 {place}", rest.len()),
    };
    apply_one(
        world,
        Action::Edit {
            label,
            op: EditOp::Batch(ops),
            gesture: None,
        },
    );
}
