use engine_app::{App, AppArgs, ClockMode, Stage};
use engine_command::{CommandPlugin, CommandQueue, CommandRequest, Json, Source, json};
use engine_ecs::{Res, ResMut};
use engine_scene::ScenePlugin;
use engine_time::Time;

use crate::{ActionMap, Actions, InputEvent, InputPlugin, InputQueue, KeyCode, Keys};

#[derive(Default)]
struct Log(Vec<(u64, bool, bool, f32)>);

fn record(time: Res<Time>, actions: Res<Actions>, mut log: ResMut<Log>) {
    log.0.push((
        time.frame(),
        actions.pressed("jump"),
        actions.just_pressed("jump"),
        actions.axis("left", "right"),
    ));
}

fn app() -> App {
    let mut app = App::new();
    app.insert_resource(AppArgs {
        journal_dir: std::env::temp_dir().join(format!("rustengine-input-{}", std::process::id())),
        ..AppArgs::default()
    })
    .insert_resource(
        ActionMap::default()
            .bind("jump", KeyCode::Space)
            .bind("left", KeyCode::A)
            .bind("right", KeyCode::D)
            .bind("right", KeyCode::ArrowRight),
    )
    .insert_resource(Log::default())
    .set_clock(ClockMode::Fixed(Time::DEFAULT_FIXED_STEP))
    .add_plugins(ScenePlugin)
    .add_plugins(CommandPlugin)
    .add_plugins(InputPlugin)
    .add_systems(Stage::Update, record);
    app
}

fn send(app: &App, method: &str, params: Json) {
    app.world()
        .resource::<CommandQueue>()
        .unwrap()
        .sender()
        .send(CommandRequest {
            method: method.into(),
            params,
            source: Source::Remote,
            reply: None,
        });
}

#[test]
fn tap_is_pressed_for_exactly_one_frame() {
    let mut app = app();
    send(&app, "input.key", json!({"key": "Space"}));
    for _ in 0..3 {
        app.update();
    }
    let log = &app.world().resource::<Log>().unwrap().0;
    assert_eq!(
        log.iter()
            .map(|&(f, p, j, _)| (f, p, j))
            .collect::<Vec<_>>(),
        [(1, true, true), (2, false, false), (3, false, false)]
    );
}

#[test]
fn real_and_synthetic_input_share_the_pipeline() {
    let mut app = app();
    // 창에서 온 것처럼 큐에 직접
    let queue = app.world().resource::<InputQueue>().unwrap().clone();
    queue.push(InputEvent::Key {
        key: KeyCode::ArrowRight,
        pressed: true,
    });
    app.update();
    // AI가 보낸 것: 누른 채로 유지
    send(&app, "input.key", json!({"key": "A", "mode": "Press"}));
    app.update();
    send(
        &app,
        "input.key",
        json!({"key": "ArrowRight", "mode": "Release"}),
    );
    app.update();
    let axes: Vec<f32> = app
        .world()
        .resource::<Log>()
        .unwrap()
        .0
        .iter()
        .map(|e| e.3)
        .collect();
    assert_eq!(axes, [1.0, 0.0, -1.0], "오른쪽 → 둘 다(0) → 왼쪽만");
    assert!(app.world().resource::<Keys>().unwrap().pressed(KeyCode::A));
}

#[test]
fn unknown_key_name_is_rejected_with_hint() {
    let mut app = app();
    let registry = app
        .world_mut()
        .remove_resource::<engine_command::CommandRegistry>()
        .unwrap();
    let err = registry
        .execute(
            app.world_mut(),
            Source::Local,
            "input.key",
            &json!({"key": "Spacebar"}),
        )
        .unwrap_err();
    assert_eq!(err.code, "INVALID_ARGS");
    assert!(err.message.contains("Spacebar"), "{err}");
}
