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

/// 이미 눌린 액션에 묶인 두 번째 입력을 눌러도 `just_pressed`가 다시 켜지지 않고, 하나를 떼도 `just_released`가 아니다.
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

/// 이미 누른 채인 키에 Tap을 보내도 다음 프레임에 떼지 않는다.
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

/// 창 모드처럼 실제 시계 + 장치 입력으로 돈 세션을 저널로 녹화 → 헤드리스(고정 시계)로 재생하면 같은 결과.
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
        // 프레임 간격이 들쭉날쭉한 실제 실행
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
    // 재생 중에 들어온 실제 입력은 버린다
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
