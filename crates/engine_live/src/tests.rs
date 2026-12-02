//! 2단 재시작을 한 프로세스 안에서 재현한다 (두 버전의 `Player`는 이름이 같은 다른 타입).

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use engine_app::{App, AppArgs, ClockMode};
use engine_command::{CommandRegistry, Source};
use engine_ecs::{Name, World};
use engine_scene::SceneAppExt;
use engine_time::Time;
use engine_transform::Transform;
use serde_json::json;

use crate::{LivePlugin, schema_changes};

mod old {
    use engine_ecs::Component;
    use engine_reflect::Reflect;

    #[derive(Component, Reflect, Debug, Clone, Default)]
    pub struct Player {
        pub coins: u32,
        pub combo: u32,
    }
}

mod new {
    use engine_ecs::Component;
    use engine_reflect::Reflect;

    #[derive(Component, Reflect, Debug, Clone)]
    pub struct Player {
        pub coins: u32,
        pub shield: f32,
    }

    impl Default for Player {
        fn default() -> Self {
            Self {
                coins: 0,
                shield: 50.0,
            }
        }
    }
}

static NEXT: AtomicU32 = AtomicU32::new(0);

fn temp_dir() -> PathBuf {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("rustengine-live-{}-{n}", std::process::id()))
}

fn base_app(args: AppArgs) -> App {
    let mut app = App::new();
    app.insert_resource(args)
        .set_clock(ClockMode::Fixed(Time::DEFAULT_FIXED_STEP))
        .add_plugins(engine_scene::ScenePlugin)
        .add_plugins(engine_command::CommandPlugin)
        .add_plugins(engine_transform::TransformPlugin)
        .add_plugins(LivePlugin);
    app
}

fn spawn_fresh_old(world: &mut World) {
    world.spawn((
        Name::new("Player"),
        Transform::default(),
        old::Player::default(),
    ));
}

fn spawn_fresh_new(world: &mut World) {
    world.spawn((
        Name::new("Player"),
        Transform::default(),
        new::Player::default(),
    ));
}

fn command(app: &mut App, method: &str, params: serde_json::Value) -> serde_json::Value {
    let world = app.world_mut();
    let registry = world.remove_resource::<CommandRegistry>().unwrap();
    let result = registry.execute(world, Source::Local, method, &params);
    world.insert_resource(registry);
    result.unwrap_or_else(|e| panic!("{method}: {e:?}"))
}

#[test]
fn restart_keeps_world_and_maps_fields_by_name() {
    let dir = temp_dir();
    let snapshot = dir.join("snapshot.scene.ron");

    let mut before = base_app(AppArgs {
        journal_dir: dir.join("journal"),
        ..AppArgs::default()
    });
    before
        .register_component::<old::Player>()
        .add_startup_system(spawn_fresh_old);
    before.update();
    let player = engine_command::resolve_entity(before.world_mut(), "Player").unwrap();
    before
        .world_mut()
        .get_mut::<Transform>(player)
        .unwrap()
        .translation
        .x = 123.5;
    *before.world_mut().get_mut::<old::Player>(player).unwrap() =
        old::Player { coins: 7, combo: 3 };
    command(
        &mut before,
        "live.snapshot",
        json!({ "path": snapshot.display().to_string() }),
    );
    drop(before);

    let mut after = base_app(AppArgs {
        journal_dir: dir.join("journal"),
        restore: Some(snapshot.clone()),
        ..AppArgs::default()
    });
    after
        .register_component::<new::Player>()
        .add_startup_system(spawn_fresh_new);
    after.update();
    let world = after.world_mut();
    let players: Vec<_> = world
        .query::<(&new::Player, &Transform)>()
        .map(|(p, t)| (p.clone(), *t))
        .collect();
    assert_eq!(
        players.len(),
        1,
        "시작 시스템이 만든 씬은 지우고 스냅샷만 남는다"
    );
    let (p, t) = &players[0];
    assert_eq!(p.coins, 7, "같은 이름 필드는 값 유지");
    assert!((p.shield - 50.0).abs() < 1e-6, "새 필드는 Default 값");
    assert!(
        (t.translation.x - 123.5).abs() < 1e-9,
        "다른 컴포넌트도 유지"
    );

    let status = command(&mut after, "live.status", json!({}));
    let changes = status["restored"]["changes"].to_string();
    assert!(changes.contains("Player: 필드 추가 shield"), "{changes}");
    assert!(changes.contains("Player: 필드 삭제 combo"), "{changes}");
}

#[test]
fn missing_snapshot_starts_fresh() {
    let dir = temp_dir();
    let mut app = base_app(AppArgs {
        journal_dir: dir.join("journal"),
        restore: Some(dir.join("nope.scene.ron")),
        ..AppArgs::default()
    });
    app.register_component::<new::Player>()
        .add_startup_system(spawn_fresh_new);
    app.update();
    assert!(engine_command::resolve_entity(app.world_mut(), "Player").is_ok());
    let status = command(&mut app, "live.status", json!({}));
    assert!(status["restored"].is_null());
}

#[test]
fn doctor_reports_unsaved_entities_and_capturing_systems() {
    let dir = temp_dir();
    let mut app = base_app(AppArgs {
        journal_dir: dir.join("journal"),
        ..AppArgs::default()
    });
    let label = String::from("captured");
    app.add_systems(engine_app::Stage::Update, move |_: &mut World| {
        let _ = label.len();
    });
    app.world_mut().spawn(Name::new("Saved"));
    app.world_mut().spawn_empty();
    app.update();
    let doctor = command(&mut app, "live.doctor", json!({}));
    let text = doctor["checks"].to_string();
    assert!(text.contains("값을 캡처한 클로저"), "{text}");
    assert!(text.contains("재시작 때 사라집니다"), "{text}");
}

#[test]
fn schema_change_wording() {
    let mut before = crate::SchemaFields::new();
    before.insert("A".into(), vec!["x".into()]);
    before.insert("Gone".into(), vec![]);
    let mut after = crate::SchemaFields::new();
    after.insert("A".into(), vec!["x".into(), "y".into()]);
    after.insert("New".into(), vec![]);
    assert_eq!(
        schema_changes(&before, &after),
        [
            "A: 필드 추가 y (기본값)",
            "New: 새 컴포넌트",
            "Gone: 컴포넌트 삭제 (값 버림)"
        ]
    );
}

mod nested_v1 {
    use engine_reflect::Reflect;

    #[derive(Reflect, Default)]
    pub struct Inner {
        pub a: f32,
    }

    #[derive(Reflect, Default)]
    pub enum Mode {
        #[default]
        Idle,
        Charge {
            power: u32,
        },
    }

    #[derive(Reflect, Default)]
    pub struct Outer {
        pub inner: Inner,
        pub mode: Mode,
        pub list: Vec<Inner>,
    }
}

mod nested_v2 {
    use engine_reflect::Reflect;

    #[derive(Reflect, Default)]
    pub struct Inner {
        pub a: u32,
    }

    #[derive(Reflect, Default)]
    pub enum Mode {
        #[default]
        Idle,
        Charge {
            power: f32,
        },
    }

    #[derive(Reflect, Default)]
    pub struct Outer {
        pub inner: Inner,
        pub mode: Mode,
        pub list: Vec<Inner>,
    }
}

#[test]
fn deep_signature_sees_nested_changes() {
    use engine_reflect::Reflect;
    let call = |f: fn() -> engine_reflect::TypeInfo| f();
    let v1 = crate::deep_signature(&nested_v1::Outer::type_info(), &call);
    let v2 = crate::deep_signature(&nested_v2::Outer::type_info(), &call);
    assert_eq!(
        crate::fields_of(&nested_v1::Outer::type_info()),
        crate::fields_of(&nested_v2::Outer::type_info()),
        "윗단 필드 이름은 같다"
    );
    for line in ["inner.a: f32", "mode.Charge.power: u32", "list.[].a: f32"] {
        assert!(v1.iter().any(|l| l == line), "{line} 없음: {v1:?}");
    }
    let mut before = crate::SchemaFields::new();
    before.insert("Outer".into(), v1);
    let mut after = crate::SchemaFields::new();
    after.insert("Outer".into(), v2);
    let changes = schema_changes(&before, &after).join("; ");
    assert!(changes.contains("inner.a: u32"), "{changes}");
    assert!(changes.contains("mode.Charge.power: f32"), "{changes}");
    assert!(changes.contains("list.[].a: u32"), "{changes}");
}

mod scripting {
    use engine_ecs::Component;
    use engine_reflect::Reflect;

    /// `engine_script`의 `Script`와 같은 이름 (이름으로 찾는다).
    #[derive(Component, Reflect, Debug, Clone, Default)]
    pub struct Script {
        pub path: String,
    }
}

#[test]
fn restoring_scripted_entities_warns_about_luau_state() {
    let dir = temp_dir();
    let snapshot = dir.join("snapshot.scene.ron");
    let mut before = base_app(AppArgs {
        journal_dir: dir.join("journal"),
        ..AppArgs::default()
    });
    before.register_component::<scripting::Script>();
    before
        .world_mut()
        .spawn((Name::new("Coin"), scripting::Script::default()));
    before.update();
    let doctor = command(&mut before, "live.doctor", json!({})).to_string();
    assert!(doctor.contains("Luau 엔티티별 상태"), "{doctor}");
    command(
        &mut before,
        "live.snapshot",
        json!({ "path": snapshot.display().to_string() }),
    );
    drop(before);

    let mut after = base_app(AppArgs {
        journal_dir: dir.join("journal"),
        restore: Some(snapshot),
        ..AppArgs::default()
    });
    after.register_component::<scripting::Script>();
    after.update();
    let status = command(&mut after, "live.status", json!({}));
    let warnings = status["restored"]["warnings"].to_string();
    assert!(
        warnings.contains("스크립트가 붙은 엔티티 1개"),
        "{warnings}"
    );
}
