//! 프리팹: 펼치기·중첩·오류·스냅샷 왕복 (바뀐 필드만 덮어쓰기로 남는지).

use std::collections::HashMap;

use engine_ecs::{Component, Entity, Name, World};
use engine_reflect::{Reflect, Value, ron};

use crate::prefab::{PrefabLoader, PrefabRef, expand};
use crate::{SceneDoc, TypeRegistry, load_scene, save_scene, spawn_scene};

/// 체력.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
struct Health {
    current: f32,
    max: f32,
}

impl Default for Health {
    fn default() -> Self {
        Self {
            current: 100.0,
            max: 100.0,
        }
    }
}

/// 생김새: f32 소수(0.1)와 Option 생략형이 덮어쓰기 계산을 흔들지 않는지 본다.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
struct Look {
    tint: f32,
    tag: Option<String>,
}

#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
struct Speed(f32);

const SLIME: &str = r#"(
    format: 1,
    entities: {
        "slime": (
            components: {
                "Health": (current: 30.0, max: 30.0),
                "Look": (tint: 0.1, tag: "green"),
                "Name": ("Slime"),
                "Speed": (1.5),
            },
        ),
        "slime/eye": (
            parent: "slime",
            components: {"Look": (tint: 0.7), "Name": ("Eye")},
        ),
    },
)
"#;

const HAT: &str = r#"(
    format: 1,
    entities: {
        "hat": (components: {"Name": ("Hat")}),
        "hat/feather": (parent: "hat", components: {"Look": (tint: 0.2)}),
    },
)
"#;

/// 모자를 쓴 슬라임: 프리팹 안의 프리팹.
const KING: &str = r#"(
    format: 1,
    entities: {
        "king": (
            prefab: (source: (path: "prefabs/slime.prefab.ron")),
            components: {"Name": ("King")},
        ),
        "king/hat": (
            parent: "king",
            prefab: (
                source: (path: "prefabs/hat.prefab.ron"),
                overrides: {"feather": (components: {"Look": (tint: 0.9)})},
            ),
        ),
    },
)
"#;

const LEVEL: &str = r#"(
    format: 1,
    entities: {
        "slime_a": (
            prefab: (
                source: (uid: "pfb_00000001", path: "prefabs/slime.prefab.ron"),
                overrides: {
                    "eye": (
                        components: {
                            "Look": (tint: 0.25),
                        },
                    ),
                },
            ),
            components: {
                "Health": (current: 10.0),
            },
        ),
        "slime_b": (
            prefab: (
                source: (path: "prefabs/slime.prefab.ron"),
            ),
            components: {},
        ),
        "rock": (
            parent: "slime_b/eye",
            components: {
                "Name": ("Rock"),
            },
        ),
    },
)
"#;

fn files() -> HashMap<&'static str, &'static str> {
    HashMap::from([
        ("prefabs/slime.prefab.ron", SLIME),
        ("prefabs/hat.prefab.ron", HAT),
        ("prefabs/king.prefab.ron", KING),
    ])
}

fn load_from(files: &HashMap<&str, &str>, source: &PrefabRef) -> Result<String, String> {
    files
        .get(source.path.as_str())
        .map(|t| (*t).to_owned())
        .ok_or_else(|| format!("{} 없음", source.path))
}

fn parse(text: &str) -> SceneDoc {
    match SceneDoc::parse(text) {
        Ok(d) => d,
        Err(e) => panic!("{e}\n{text}"),
    }
}

fn component<'d>(doc: &'d SceneDoc, key: &str, name: &str) -> &'d Value {
    let Some(entity) = doc.entity(key) else {
        panic!("{key} 없음");
    };
    match entity.components.iter().find(|(n, _)| n == name) {
        Some((_, v)) => v,
        None => panic!("{key}.{name} 없음"),
    }
}

#[test]
fn expand_merges_overrides_and_rebases_keys() {
    let files = files();
    let expanded = match expand(&parse(LEVEL), &mut |s| load_from(&files, s)) {
        Ok(e) => e,
        Err(e) => panic!("{e}"),
    };
    let keys: Vec<&str> = expanded
        .doc
        .entities
        .iter()
        .map(|e| e.key.as_str())
        .collect();
    assert_eq!(
        keys,
        ["slime_a", "slime_a/eye", "slime_b", "slime_b/eye", "rock"]
    );
    // 루트 덮어쓰기: 준 필드만
    assert_eq!(
        ron::to_string(component(&expanded.doc, "slime_a", "Health")),
        "(current: 10.0, max: 30.0)"
    );
    assert_eq!(
        ron::to_string(component(&expanded.doc, "slime_a/eye", "Look")),
        "(tint: 0.25)"
    );
    assert_eq!(
        ron::to_string(component(&expanded.doc, "slime_b/eye", "Look")),
        "(tint: 0.7)"
    );
    assert_eq!(
        expanded
            .doc
            .entity("slime_a/eye")
            .and_then(|e| e.parent.as_deref()),
        Some("slime_a")
    );
    assert!(!expanded.doc.has_prefabs());
    let Some(link) = expanded.link("slime_a/eye") else {
        panic!("링크 없음");
    };
    assert_eq!(
        (link.instance.as_str(), link.local.as_str()),
        ("slime_a", "eye")
    );
    assert!(expanded.link("rock").is_none());
}

#[test]
fn nested_prefabs_expand_inside_out() {
    let files = files();
    let level = parse(
        r#"(format: 1, entities: {
            "boss": (
                prefab: (
                    source: (path: "prefabs/king.prefab.ron"),
                    overrides: {"hat/feather": (components: {"Look": (tag: "gold")})},
                ),
                components: {},
            ),
        })"#,
    );
    let expanded = match expand(&level, &mut |s| load_from(&files, s)) {
        Ok(e) => e,
        Err(e) => panic!("{e}"),
    };
    let keys: Vec<&str> = expanded
        .doc
        .entities
        .iter()
        .map(|e| e.key.as_str())
        .collect();
    assert_eq!(keys, ["boss", "boss/eye", "boss/hat", "boss/hat/feather"]);
    // 안쪽(king → hat 0.9)과 바깥(boss → tag) 덮어쓰기가 모두
    assert_eq!(
        ron::to_string(component(&expanded.doc, "boss/hat/feather", "Look")),
        "(tint: 0.9, tag: \"gold\")"
    );
    assert_eq!(
        expanded
            .doc
            .entity("boss/hat/feather")
            .and_then(|e| e.parent.as_deref()),
        Some("boss/hat")
    );
    // 링크는 가장 바깥 인스턴스 기준
    let Some(link) = expanded.link("boss/hat/feather") else {
        panic!("링크 없음");
    };
    assert_eq!(
        (link.instance.as_str(), link.local.as_str()),
        ("boss", "hat/feather")
    );
}

#[test]
fn expand_errors_name_the_problem() {
    let mut files = files();
    files.insert(
        "prefabs/loop.prefab.ron",
        r#"(format: 1, entities: {"a": (prefab: (source: (path: "prefabs/loop.prefab.ron")), components: {})})"#,
    );
    files.insert(
        "prefabs/two.prefab.ron",
        r#"(format: 1, entities: {"a": (components: {}), "b": (components: {})})"#,
    );
    let cases = [
        ("prefabs/loop.prefab.ron", "", "순환"),
        ("prefabs/two.prefab.ron", "", "하나여야"),
        ("prefabs/none.prefab.ron", "", "없음"),
        (
            "prefabs/slime.prefab.ron",
            r#"overrides: {"nose": (components: {})},"#,
            "없는 엔티티",
        ),
    ];
    for (path, extra, expected) in cases {
        let text = format!(
            r#"(format: 1, entities: {{"x": (prefab: (source: (path: "{path}"), {extra}), components: {{}})}})"#
        );
        match expand(&parse(&text), &mut |s| load_from(&files, s)) {
            Ok(_) => panic!("{path}: 실패해야 함"),
            Err(e) => assert!(e.to_string().contains(expected), "{path}: {e}"),
        }
    }
    // 펼친 키가 다른 엔티티와 겹침
    let clash = parse(
        r#"(format: 1, entities: {
            "s": (prefab: (source: (path: "prefabs/slime.prefab.ron")), components: {}),
            "s/eye": (components: {}),
        })"#,
    );
    match expand(&clash, &mut |s| load_from(&files, s)) {
        Ok(_) => panic!("키 충돌이 통과함"),
        Err(e) => assert!(e.to_string().contains("겹칩니다"), "{e}"),
    }
}

#[test]
fn prefab_use_text_round_trip() {
    let doc = parse(LEVEL);
    let text = doc.to_ron();
    assert_eq!(parse(&text), doc);
    assert_eq!(text, LEVEL, "to_ron 배치가 손으로 쓴 형식과 같다");
}

#[test]
fn spawn_scene_refuses_unexpanded_instances() {
    let mut world = World::new();
    let registry = TypeRegistry::new();
    match spawn_scene(&mut world, &registry, &parse(LEVEL)) {
        Ok(_) => panic!("펼치지 않은 인스턴스를 만듦"),
        Err(e) => assert!(e.to_string().contains("펼쳐야"), "{e}"),
    }
    assert_eq!(world.entity_count(), 0);
}

// ── 월드 왕복 ──────────────────────────────────────────────────────────────

fn test_loader(world: &World, source: &PrefabRef) -> Result<String, String> {
    let _ = world; // 테스트 로더는 고정 표에서 읽는다
    load_from(&files(), source)
}

fn new_world() -> World {
    let mut world = World::new();
    let mut registry = TypeRegistry::new();
    registry
        .register::<Health>()
        .register::<Look>()
        .register::<Speed>();
    world.insert_resource(registry);
    world.insert_resource(PrefabLoader(test_loader));
    world
}

fn find(world: &mut World, name: &str) -> Entity {
    let found = world
        .query::<(Entity, &Name)>()
        .find(|(_, n)| n.as_str() == name);
    match found {
        Some((e, _)) => e,
        None => panic!("{name} 없음"),
    }
}

fn by_key(world: &mut World, key: &str) -> Entity {
    let found = world
        .query::<(Entity, &crate::SceneKey)>()
        .find(|(_, k)| k.key == key);
    match found {
        Some((e, _)) => e,
        None => panic!("{key} 없음"),
    }
}

fn save(world: &World) -> String {
    match save_scene(world) {
        Ok(t) => t,
        Err(e) => panic!("{e}"),
    }
}

#[test]
fn unchanged_world_saves_the_same_instances() {
    let mut world = new_world();
    if let Err(e) = load_scene(&mut world, LEVEL) {
        panic!("{e}");
    }
    assert_eq!(world.entity_count(), 5);
    // f32 0.1 · Option 생략형("green")이 덮어쓰기로 새지 않는다
    assert_eq!(save(&world), LEVEL);
}

#[test]
fn changed_parts_become_field_overrides() {
    let mut world = new_world();
    if let Err(e) = load_scene(&mut world, LEVEL) {
        panic!("{e}");
    }
    let b = by_key(&mut world, "slime_b");
    if let Some(h) = world.get_mut::<Health>(b) {
        h.max = 50.0;
    }
    world.remove::<Speed>(b);
    let eye = by_key(&mut world, "slime_b/eye");
    world.insert(eye, Health::default());
    let saved = save(&world);
    let doc = parse(&saved);
    let Some(prefab) = doc.entity("slime_b").and_then(|e| e.prefab.as_ref()) else {
        panic!("slime_b가 인스턴스로 남지 않음:\n{saved}");
    };
    assert_eq!(prefab.removed, ["Speed"]);
    assert_eq!(
        ron::to_string(component(&doc, "slime_b", "Health")),
        "(max: 50.0)",
        "바꾼 필드만"
    );
    let Some(eye) = prefab.override_of("eye") else {
        panic!("eye 덮어쓰기 없음:\n{saved}");
    };
    assert_eq!(eye.components.len(), 1, "새로 붙인 Health만: {eye:?}");
    assert!(
        doc.entity("slime_b/eye").is_none(),
        "부품은 따로 저장하지 않는다"
    );
    // 다시 읽으면 같은 월드
    let mut again = new_world();
    if let Err(e) = load_scene(&mut again, &saved) {
        panic!("{e}");
    }
    assert_eq!(save(&again), saved);
    let rock = find(&mut again, "Rock");
    assert!(
        again.parent(rock).is_some(),
        "인스턴스 부품에 붙인 자식 유지"
    );
}

// ── 핫 리로드 ──────────────────────────────────────────────────────────────

/// 바꿀 수 있는 프리팹 파일 표 (핫 리로드 테스트용).
struct TestFiles(HashMap<String, String>);

fn files_loader(world: &World, source: &PrefabRef) -> Result<String, String> {
    world
        .resource::<TestFiles>()
        .and_then(|f| f.0.get(&source.path).cloned())
        .ok_or_else(|| format!("{} 없음", source.path))
}

fn reload_world() -> World {
    let mut world = new_world();
    world.insert_resource(TestFiles(
        files()
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect(),
    ));
    world.insert_resource(PrefabLoader(files_loader));
    world
}

fn set_file(world: &mut World, path: &str, text: &str) {
    if let Some(files) = world.resource_mut::<TestFiles>() {
        files.0.insert(path.to_owned(), text.to_owned());
    }
}

fn refresh(world: &mut World) -> crate::PrefabRefresh {
    let Some(registry) = world.remove_resource::<TypeRegistry>() else {
        panic!("레지스트리 없음");
    };
    let out = crate::refresh_prefab_instances(world, &registry);
    world.insert_resource(registry);
    out
}

#[test]
fn hot_reload_keeps_overrides_and_entity_ids() {
    let mut world = reload_world();
    if let Err(e) = load_scene(&mut world, LEVEL) {
        panic!("{e}");
    }
    let b = by_key(&mut world, "slime_b");
    // 실행 중에 바꾼 값도 덮어쓰기로 본다
    if let Some(h) = world.get_mut::<Health>(b) {
        h.current = 5.0;
    }
    let changed = SLIME
        .replace("\"Health\": (current: 30.0, max: 30.0)", "\"Health\": (current: 30.0, max: 40.0)")
        .replace("\"Speed\": (1.5)", "\"Speed\": (3.0)")
        .replace("\"Look\": (tint: 0.7)", "\"Look\": (tint: 0.6)")
        .replace(
            "    },\n)",
            "        \"slime/tail\": (parent: \"slime\", components: {\"Name\": (\"Tail\")}),\n    },\n)",
        );
    set_file(&mut world, "prefabs/slime.prefab.ron", &changed);
    let out = refresh(&mut world);
    assert_eq!(out.instances, 2);
    assert!(out.errors.is_empty(), "{:?}", out.errors);
    assert_eq!(out.spawned, ["slime_a/tail", "slime_b/tail"]);

    let a = by_key(&mut world, "slime_a");
    assert_eq!(by_key(&mut world, "slime_b"), b, "엔티티 ID 유지");
    assert_eq!(world.get::<Speed>(a), Some(&Speed(3.0)));
    assert_eq!(
        world.get::<Health>(a),
        Some(&Health {
            current: 10.0,
            max: 40.0
        }),
        "덮어쓴 current 유지, 원본 max는 새 값"
    );
    assert_eq!(
        world.get::<Health>(b),
        Some(&Health {
            current: 5.0,
            max: 40.0
        })
    );
    let eye_a = by_key(&mut world, "slime_a/eye");
    let eye_b = by_key(&mut world, "slime_b/eye");
    assert_eq!(world.get::<Look>(eye_a).map(|l| l.tint), Some(0.25));
    assert_eq!(world.get::<Look>(eye_b).map(|l| l.tint), Some(0.6));
    let tail = by_key(&mut world, "slime_a/tail");
    assert_eq!(world.parent(tail), Some(a));
    let rock = find(&mut world, "Rock");
    assert_eq!(
        world.parent(rock),
        Some(eye_b),
        "인스턴스에 붙인 엔티티 유지"
    );

    // 저장: 실행 중 값만 덮어쓰기, 새 부품은 따로 저장하지 않는다
    let saved = save(&world);
    let doc = parse(&saved);
    assert_eq!(
        ron::to_string(component(&doc, "slime_b", "Health")),
        "(current: 5.0)"
    );
    assert!(doc.entity("slime_a/tail").is_none());

    // 꼬리를 다시 빼면 지운다. 바뀐 것이 없으면 아무것도 안 한다
    set_file(
        &mut world,
        "prefabs/slime.prefab.ron",
        SLIME
            .replace("\"Speed\": (1.5)", "\"Speed\": (3.0)")
            .as_str(),
    );
    let out = refresh(&mut world);
    assert_eq!(out.despawned.len(), 2, "{out:?}");
    let again = refresh(&mut world);
    assert!(
        again.changed.is_empty() && again.spawned.is_empty() && again.despawned.is_empty(),
        "{again:?}"
    );
}
