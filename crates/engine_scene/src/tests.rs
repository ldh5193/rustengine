use engine_ecs::{Component, Entity, Name, World};
use engine_reflect::Reflect;

use crate::{SceneDoc, SceneError, TypeRegistry, load_scene, save_scene, schema};

/// 체력.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
struct Health {
    /// 현재 체력
    current: f32,
    /// 최대 체력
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

#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
enum Mood {
    #[default]
    Calm,
    Angry(u8),
}

#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
struct Inventory {
    items: Vec<String>,
    gold: u32,
}

fn world() -> World {
    let mut world = World::new();
    let mut registry = TypeRegistry::new();
    registry
        .register::<Health>()
        .register::<Mood>()
        .register::<Inventory>();
    world.insert_resource(registry);
    world
}

fn find(world: &mut World, name: &str) -> Entity {
    let found = world
        .query::<(Entity, &Name)>()
        .find(|(_, n)| n.as_str() == name);
    let Some((entity, _)) = found else {
        panic!("{name} 없음");
    };
    entity
}

const LEVEL: &str = r#"(
    format: 1,
    entities: {
        "player": (
            components: {
                "Health": (current: 50.0),
                "Inventory": (items: ["sword", "potion"]),
                "Name": ("Player"),
            },
        ),
        "player/weapon": (
            parent: "player",
            components: {
                "Mood": Angry(3),
                "Name": ("Weapon"),
            },
        ),
    },
)
"#;

#[test]
fn save_edit_load_round_trip() {
    // 1) 씬 로드
    let mut a = world();
    let report = load_scene(&mut a, LEVEL).unwrap();
    assert_eq!(report.entities.len(), 2);
    assert_eq!(report.warnings, Vec::<String>::new());
    let player = find(&mut a, "Player");
    assert_eq!(
        a.get::<Health>(player),
        Some(&Health {
            current: 50.0,
            max: 100.0
        }),
        "빠진 필드는 기본값"
    );
    let weapon = find(&mut a, "Weapon");
    assert_eq!(a.parent(weapon), Some(player));

    // 2) 저장 → 원본과 같은 텍스트 (키·순서·기본값 생략 유지)
    let saved = save_scene(&a).unwrap();
    assert_eq!(saved, LEVEL, "저장 결과:\n{saved}");

    // 3) 텍스트 수정 → 다시 로드 → 수정이 반영된 월드
    let edited = saved.replace("current: 50.0", "current: 75.0, max: 120.0");
    let mut b = world();
    load_scene(&mut b, &edited).unwrap();
    let player = find(&mut b, "Player");
    assert_eq!(
        b.get::<Health>(player),
        Some(&Health {
            current: 75.0,
            max: 120.0
        })
    );
    // 4) 다시 저장하면 수정한 텍스트와 같다 (왕복 안정)
    assert_eq!(save_scene(&b).unwrap(), edited);
}

#[test]
fn new_entities_get_keys_from_name_path() {
    let mut world = world();
    let boss = world.spawn((Name::new("Big Boss"), Health::default()));
    let helm = world.spawn(Name::new("Helm"));
    world.set_parent(helm, boss).unwrap();
    world.spawn(Mood::Calm); // 이름 없음, 모두 기본값
    let doc = SceneDoc::parse(&save_scene(&world).unwrap()).unwrap();
    let keys: Vec<&str> = doc.entities.iter().map(|e| e.key.as_str()).collect();
    assert_eq!(keys, ["big_boss", "big_boss/helm", "entity_2"]);
    assert_eq!(
        doc.entity("big_boss/helm").unwrap().parent.as_deref(),
        Some("big_boss")
    );
    let health = &doc.entity("big_boss").unwrap().components[0];
    assert_eq!(health.0, "Health");
    // 전부 기본값이면 `"Health": ()`로 저장되고, 다시 읽으면 Unit(= 필드 없음)이 된다.
    assert_eq!(health.1, engine_reflect::Value::Unit);
}

#[test]
fn unknown_things_warn_and_bad_values_roll_back() {
    let mut world = world();
    let text = r#"(format: 1, entities: {
        "a": (components: {"Health": (current: 1.0, armor: 5.0), "Shield": (hp: 3)}),
    })"#;
    let report = load_scene(&mut world, text).unwrap();
    assert_eq!(
        report.warnings,
        [
            "entities.a.components.Health.armor: 알 수 없는 필드 (무시)",
            "entities.a.components.Shield: 등록되지 않은 컴포넌트 (무시)"
        ]
    );

    let mut world = self::world();
    let bad = r#"(format: 1, entities: {
        "ok": (components: {"Name": ("Fine")}),
        "bad": (components: {"Health": (current: "full")}),
    })"#;
    let err = load_scene(&mut world, bad).unwrap_err();
    assert_eq!(
        err.to_string(),
        "entities.bad.components.Health: current: 실수을(를) 기대했지만 문자열이(가) 왔습니다"
    );
    assert_eq!(
        world.entity_count(),
        0,
        "실패하면 이번에 만든 엔티티도 되돌린다"
    );

    let orphan = r#"(format: 1, entities: {"a": (parent: "ghost", components: {})})"#;
    assert!(matches!(
        load_scene(&mut world, orphan),
        Err(SceneError::UnknownParent { .. })
    ));
    assert!(matches!(
        load_scene(&mut world, "(format: 2, entities: {})"),
        Err(SceneError::Format(2))
    ));
}

#[test]
fn schema_validates_without_the_engine_types() {
    let world = world();
    let schema = schema::export(world.resource::<TypeRegistry>().unwrap());
    // JSON으로 내보냈다가 다시 읽어도 같다 (CLI는 이 파일만 본다)
    let json = serde_json::to_string_pretty(&schema).unwrap();
    let schema: schema::Schema = serde_json::from_str(&json).unwrap();
    assert_eq!(
        schema.components["Health"].default,
        "(current: 100.0, max: 100.0)"
    );

    let doc = SceneDoc::parse(LEVEL).unwrap();
    assert!(
        schema.validate(&doc).is_empty(),
        "{:?}",
        schema.validate(&doc)
    );

    let broken = SceneDoc::parse(
        r#"(format: 1, entities: {"p": (parent: "x", components: {
            "Health": (curent: 1.0),
            "Mood": Furious,
            "Inventory": (gold: -5, items: [1]),
            "Shield": (),
        })})"#,
    )
    .unwrap();
    let messages: Vec<String> = schema
        .validate(&broken)
        .iter()
        .map(|i| format!("{}: {}", i.path, i.message))
        .collect();
    assert_eq!(
        messages,
        [
            "entities.p.parent: 부모 `x`가 씬에 없습니다",
            "entities.p.components.Health.curent: `Health`에 없는 필드 (있는 필드: current, max)",
            "entities.p.components.Inventory.gold: -5은(는) u32 범위(0..=4294967295)를 벗어납니다",
            "entities.p.components.Inventory.items.0: String여야 하는데 정수입니다",
            "entities.p.components.Mood: `Mood`에 `Furious` 변형이 없습니다 (있는 변형: Calm, Angry)",
            "entities.p.components.Shield: 스키마에 없는 컴포넌트 (등록된 것: Health, Inventory, Mood, Name)",
        ]
    );

    let filled = schema.fill_defaults(&doc);
    let health = &filled.entity("player").unwrap().components[0].1;
    assert_eq!(
        engine_reflect::ron::to_string(health),
        "(current: 50.0, max: 100.0)"
    );
}
