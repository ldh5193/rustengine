use engine_app::{App, AppArgs, ClockMode, Stage};
use engine_command::{CommandPlugin, CommandQueue, CommandRequest, Json, Source, json};
use engine_ecs::{Res, ResMut};
use engine_scene::ScenePlugin;
use engine_time::Time;

use crate::{
    ActionMap, Actions, GamepadAxis, GamepadButton, InputCapture, InputEvent, InputPlugin,
    InputQueue, KeyCode, Keys,
};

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
            .bind("right", KeyCode::ArrowRight)
            .bind("jump", GamepadButton::South)
            .bind("left", GamepadAxis::LeftStickX.negative())
            .bind("right", GamepadAxis::LeftStickX.positive()),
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
    let queue = app.world().resource::<InputQueue>().unwrap().clone();
    queue.push(InputEvent::Key {
        key: KeyCode::ArrowRight,
        pressed: true,
    });
    app.update();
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
}

#[test]
fn second_binding_does_not_retrigger_action_edges() {
    let mut app = app();
    let edges = |app: &App| {
        let a = app.world().resource::<Actions>().unwrap();
        (
            a.pressed("right"),
            a.just_pressed("right"),
            a.just_released("right"),
        )
    };
    send(&app, "input.key", json!({"key": "D", "mode": "Press"}));
    app.update();
    assert_eq!(edges(&app), (true, true, false));
    send(
        &app,
        "input.key",
        json!({"key": "ArrowRight", "mode": "Press"}),
    );
    app.update();
    assert_eq!(edges(&app), (true, false, false), "이미 눌린 액션");
    send(&app, "input.key", json!({"key": "D", "mode": "Release"}));
    app.update();
    assert_eq!(edges(&app), (true, false, false), "ArrowRight가 아직 눌림");
    send(
        &app,
        "input.key",
        json!({"key": "ArrowRight", "mode": "Release"}),
    );
    app.update();
    assert_eq!(edges(&app), (false, false, true));
}

#[test]
fn tap_on_held_key_keeps_it_held() {
    let mut app = app();
    send(&app, "input.key", json!({"key": "Space", "mode": "Press"}));
    app.update();
    send(&app, "input.key", json!({"key": "Space"}));
    for _ in 0..3 {
        app.update();
    }
    assert!(
        app.world()
            .resource::<Keys>()
            .unwrap()
            .pressed(KeyCode::Space)
    );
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

#[derive(Default)]
struct Walker(f64);

fn walk(time: Res<Time>, keys: Res<Keys>, mut walker: ResMut<Walker>) {
    if keys.pressed(KeyCode::D) {
        walker.0 += f64::from(time.delta_secs());
    }
}

fn session_app(args: AppArgs, clock: ClockMode) -> App {
    let mut app = App::new();
    app.insert_resource(args)
        .insert_resource(Walker::default())
        .set_clock(clock)
        .add_plugins(ScenePlugin)
        .add_plugins(CommandPlugin)
        .add_plugins(InputPlugin)
        .add_systems(Stage::Update, walk);
    app
}

#[test]
fn real_session_replays_bit_for_bit() {
    let dir = std::env::temp_dir().join(format!("rustengine-input-session-{}", std::process::id()));
    let args = AppArgs {
        journal_dir: dir.clone(),
        ..AppArgs::default()
    };
    let mut live = session_app(args.clone(), ClockMode::Real);
    let device = live.world().resource::<InputQueue>().unwrap().clone();
    for frame in 1..=40u64 {
        match frame {
            5 => device.push(InputEvent::Key {
                key: KeyCode::D,
                pressed: true,
            }),
            25 => device.push(InputEvent::Key {
                key: KeyCode::D,
                pressed: false,
            }),
            _ => {}
        }
        std::thread::sleep(std::time::Duration::from_micros(500 + (frame % 7) * 900));
        live.update();
    }
    let walked = live.world().resource::<Walker>().unwrap().0;
    let journal = live
        .world()
        .resource::<engine_command::Journal>()
        .unwrap()
        .path()
        .unwrap()
        .to_path_buf();
    assert!(walked > 0.0);

    let mut replay = session_app(
        AppArgs {
            replay: Some(journal.clone()),
            ..args
        },
        ClockMode::Fixed(Time::DEFAULT_FIXED_STEP),
    );
    let stray = replay.world().resource::<InputQueue>().unwrap().clone();
    for frame in 1..=40u64 {
        if frame == 10 {
            stray.push(InputEvent::Key {
                key: KeyCode::D,
                pressed: false,
            });
        }
        replay.update();
    }
    let replayed = replay.world().resource::<Walker>().unwrap().0;
    assert_eq!(
        walked.to_bits(),
        replayed.to_bits(),
        "{walked} vs {replayed} ({})",
        journal.display()
    );
    let text = engine_platform::fs::read_text(&journal).unwrap();
    assert!(text.contains(r#""clock":"real""#), "{text}");
    assert!(
        text.contains(r#"{"frame":5,"input":[{"down":true,"key":"D"}]}"#),
        "{text}"
    );
}

#[test]
fn stick_is_analog_past_the_deadzone_and_pad_buttons_tap() {
    let mut app = app();
    let stick = |app: &App, value: f32| {
        send(
            app,
            "input.gamepad",
            json!({"axis": "LeftStickX", "value": value}),
        );
    };
    stick(&app, 0.6);
    send(&app, "input.gamepad", json!({"button": "South"}));
    app.update();
    stick(&app, 0.1);
    app.update();
    stick(&app, -1.0);
    app.update();
    let log = &app.world().resource::<Log>().unwrap().0;
    assert_eq!(
        log.iter()
            .map(|&(_, p, j, a)| (p, j, (a * 1000.0).round() / 1000.0))
            .collect::<Vec<_>>(),
        [(true, true, 0.5), (false, false, 0.0), (false, false, -1.0)],
        "데드존 0.2: 0.6 → 0.5, 0.1 → 0, South 탭은 한 프레임"
    );
    let actions = app.world().resource::<Actions>().unwrap();
    assert!(actions.pressed("left"), "세기 1 ≥ 0.5 = 눌림");
}

#[test]
fn pad_events_survive_the_journal() {
    let events = [
        InputEvent::PadButton {
            pad: 1,
            button: GamepadButton::DPadLeft,
            pressed: true,
        },
        InputEvent::PadAxis {
            pad: 0,
            axis: GamepadAxis::RightTrigger,
            value: 0.75,
        },
        InputEvent::PadConnected {
            pad: 2,
            connected: false,
        },
        InputEvent::Text('한'),
    ];
    for event in events {
        assert_eq!(
            crate::record::from_json(&crate::record::to_json(event)),
            Some(event)
        );
    }
}

#[test]
fn captured_keyboard_keeps_keys_out_of_actions_but_not_pads() {
    let mut app = app();
    app.insert_resource(InputCapture {
        pointer: false,
        keyboard: true,
    });
    send(&app, "input.key", json!({"key": "Space", "mode": "Press"}));
    app.update();
    send(
        &app,
        "input.gamepad",
        json!({"button": "South", "mode": "Press"}),
    );
    app.update();
    let log = &app.world().resource::<Log>().unwrap().0;
    assert_eq!(
        log.iter().map(|&(_, p, _, _)| p).collect::<Vec<_>>(),
        [false, true],
        "글자 칸에 포커스: 키는 액션에 안 들어가고 패드는 들어간다"
    );
    assert!(
        app.world()
            .resource::<Keys>()
            .unwrap()
            .pressed(KeyCode::Space),
        "키 상태 자체는 남는다"
    );
}
