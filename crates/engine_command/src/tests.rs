use engine_app::{App, AppArgs, ClockMode, Stage};
use engine_ecs::{Component, Name, World};
use engine_reflect::Reflect;
use engine_scene::{SceneAppExt, ScenePlugin};
use engine_time::Time;
use serde_json::{Value as Json, json};

use crate::{
    Access, Command, CommandContext, CommandError, CommandPlugin, CommandQueue, CommandRegistry,
    CommandRequest, CommandResponse, Journal, Replay, Source, codes,
};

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

/// 고정 틱마다 1씩 깎는다.
fn drain(world: &mut World) {
    for health in world.query::<&mut Health>() {
        health.current -= 1.0;
    }
}

fn app() -> App {
    // 테스트는 병렬로 돈다: 저널 폴더를 앱마다 따로 써야 서로의 기록이 섞이지 않는다.
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut app = App::new();
    let args = AppArgs {
        journal_dir: std::env::temp_dir().join(format!(
            "rustengine-test-journal-{}-{n}",
            std::process::id()
        )),
        ..AppArgs::default()
    };
    app.insert_resource(args)
        .set_clock(ClockMode::Fixed(Time::DEFAULT_FIXED_STEP))
        .add_plugins(ScenePlugin)
        .add_plugins(CommandPlugin)
        .register_component::<Health>()
        .add_systems(Stage::FixedUpdate, drain);
    app.world_mut().spawn((
        Name::new("Slime"),
        Health {
            current: 30.0,
            max: 30.0,
        },
    ));
    app
}

/// 즉시 실행 (큐를 거치지 않음).
fn call(app: &mut App, method: &str, params: &Json) -> Result<Json, CommandError> {
    let registry = app
        .world_mut()
        .remove_resource::<CommandRegistry>()
        .unwrap();
    let result = registry.execute(app.world_mut(), Source::Local, method, params);
    app.world_mut().insert_resource(registry);
    result
}

/// 큐에 넣고, 응답을 받을 공유 칸을 돌려준다.
fn send(
    app: &App,
    method: &str,
    params: Json,
) -> std::sync::Arc<std::sync::Mutex<Option<CommandResponse>>> {
    let slot = std::sync::Arc::new(std::sync::Mutex::new(None));
    let out = slot.clone();
    app.world()
        .resource::<CommandQueue>()
        .unwrap()
        .sender()
        .send(CommandRequest {
            method: method.into(),
            params,
            source: Source::Remote,
            reply: Some(Box::new(move |r| *out.lock().unwrap() = Some(r))),
        });
    slot
}

fn hp(app: &mut App) -> f32 {
    app.world_mut().query::<&Health>().next().unwrap().current
}

#[test]
fn list_and_describe_come_from_doc_comments() {
    let mut app = app();
    let list = call(&mut app, "cmd.list", &Json::Null).unwrap();
    let step = list["commands"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "time.step")
        .unwrap();
    assert_eq!(step["access"], "write");
    assert!(
        step["summary"]
            .as_str()
            .unwrap()
            .starts_with("멈춘 상태에서 N프레임만")
    );

    let described = call(&mut app, "cmd.describe", &json!({"name": "time.step"})).unwrap();
    assert_eq!(described["params"]["type"], "object");
    assert_eq!(
        described["params"]["properties"]["frames"]["anyOf"][0]["type"],
        "integer"
    );
}

#[test]
fn errors_have_codes_and_hints() {
    let mut app = app();
    let err = call(&mut app, "time.stop", &Json::Null).unwrap_err();
    assert_eq!(err.code, codes::UNKNOWN_COMMAND);
    assert!(err.hint.unwrap().contains("time.step"), "비슷한 명령 제안");

    let err = call(&mut app, "entity.get", &json!({"entity": "Slme"})).unwrap_err();
    assert_eq!(err.code, codes::ENTITY_NOT_FOUND);
    assert!(err.hint.unwrap().contains("Slime"));

    let err = call(&mut app, "time.step", &json!({"frames": "many"})).unwrap_err();
    assert_eq!(err.code, codes::INVALID_ARGS);

    let err = call(
        &mut app,
        "component.set",
        &json!({"entity": "Slime", "component": "Health", "path": "maxx", "value": 1}),
    )
    .unwrap_err();
    assert_eq!(err.code, codes::INVALID_VALUE);
    assert!(err.message.contains("current, max"), "{err}");
}

#[test]
fn set_get_spawn_despawn() {
    let mut app = app();
    let set = call(
        &mut app,
        "component.set",
        &json!({"entity": "Slime", "component": "Health", "path": "max", "value": 50}),
    )
    .unwrap();
    assert_eq!(set["before"], json!({"current": 30.0, "max": 30.0}));
    assert_eq!(set["after"], json!({"current": 30.0, "max": 50.0}));

    let got = call(&mut app, "entity.get", &json!({"entity": "Slime"})).unwrap();
    assert_eq!(got["components"]["Health"]["max"], 50.0);
    assert_eq!(got["components"]["Name"], "Slime");

    let spawned = call(
        &mut app,
        "entity.spawn",
        &json!({"name": "Bat", "components": {"Health": {"max": 5}}}),
    )
    .unwrap();
    assert_eq!(spawned["components"], json!(["Health", "Name"]));
    let bat = call(&mut app, "entity.get", &json!({"entity": "Bat"})).unwrap();
    assert_eq!(
        bat["components"]["Health"],
        json!({"current": 100.0, "max": 5.0}),
        "빠진 필드는 기본값"
    );

    let found = call(
        &mut app,
        "world.query",
        &json!({"with": ["Health"], "name": "a"}),
    )
    .unwrap();
    assert_eq!(found["count"], 1, "이름에 a: Bat만 (Slime 아님)");

    call(&mut app, "entity.despawn", &json!({"entity": "Bat"})).unwrap();
    let found = call(&mut app, "world.query", &json!({"with": ["Health"]})).unwrap();
    assert_eq!(found["count"], 1);
}

#[test]
fn snapshot_and_diff() {
    let mut app = app();
    call(&mut app, "world.snapshot", &json!({"save_as": "before"})).unwrap();
    call(
        &mut app,
        "component.set",
        &json!({"entity": "Slime", "component": "Health", "value": {"current": 1}}),
    )
    .unwrap();
    let diff = call(&mut app, "world.diff", &json!({"from": "before"})).unwrap();
    assert_eq!(diff["count"], 1);
    assert_eq!(diff["changes"][0]["path"], "Health.current");
    assert_eq!(diff["changes"][0]["after"], "1.0");

    let err = call(&mut app, "world.diff", &json!({"from": "nope"})).unwrap_err();
    assert_eq!(err.code, codes::SNAPSHOT_NOT_FOUND);
}

#[test]
fn step_runs_exact_ticks_and_holds_later_commands() {
    let mut app = app();
    app.update(); // frame 1: 고정 틱 1회 → 29
    assert!((hp(&mut app) - 29.0).abs() < 1e-6);

    let pause = send(&app, "time.pause", Json::Null);
    let step = send(&app, "time.step", json!({"frames": 3}));
    let query = send(&app, "entity.get", json!({"entity": "Slime"}));
    app.update(); // frame 2: pause, step 실행 → 이 프레임부터 틱 1회씩. query는 대기
    assert!(pause.lock().unwrap().is_some());
    let step = step.lock().unwrap().take().unwrap().result.unwrap();
    assert_eq!(
        (step["first_frame"].as_u64(), step["last_frame"].as_u64()),
        (Some(2), Some(4))
    );
    assert!(
        query.lock().unwrap().is_none(),
        "단계 진행이 끝날 때까지 대기"
    );

    for _ in 0..2 {
        app.update(); // frame 3, 4
    }
    assert!(query.lock().unwrap().is_none());
    app.update(); // frame 5: 장벽 해제 → query가 시간 갱신 전에 실행
    let response = query.lock().unwrap().take().unwrap();
    assert_eq!(response.frame, 5);
    assert_eq!(
        response.result.unwrap()["components"]["Health"]["current"],
        26.0
    );
    assert!(
        (hp(&mut app) - 26.0).abs() < 1e-6,
        "멈춘 상태라 더 줄지 않음"
    );
}

#[test]
fn journal_records_changes_and_replays_same_result() {
    let mut app = app();
    app.update();
    send(&app, "time.pause", Json::Null);
    send(&app, "entity.get", json!({"entity": "Slime"})); // 조회는 기록 안 함
    send(
        &app,
        "component.set",
        json!({"entity": "Slime", "component": "Health", "path": "current", "value": 10}),
    );
    send(&app, "time.step", json!({"frames": 2}));
    for _ in 0..5 {
        app.update();
    }
    let final_hp = hp(&mut app);
    assert!((final_hp - 8.0).abs() < 1e-6);
    let journal = app.world().resource::<Journal>().unwrap();
    assert_eq!(journal.len(), 3);
    let text = engine_platform::fs::read_text(journal.path().unwrap()).unwrap();

    // 같은 저널을 새 앱에 재생 → 같은 결과
    let mut replayed = self::app();
    replayed.insert_resource(Replay::parse(&text).unwrap());
    for _ in 0..6 {
        replayed.update();
    }
    assert!((hp(&mut replayed) - final_hp).abs() < 1e-6);
}

/// 게임 명령도 같은 방식으로 등록된다.
#[derive(Reflect, Default)]
struct Heal {
    /// 대상
    entity: String,
}

impl Command for Heal {
    const NAME: &'static str = "game.heal";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let entity = ctx.resolve_entity(&self.entity)?;
        let health = ctx
            .world
            .get_mut::<Health>(entity)
            .ok_or_else(|| CommandError::new(codes::COMPONENT_MISSING, "Health가 없습니다"))?;
        health.current = health.max;
        Ok(json!({ "current": health.current }))
    }
}

#[test]
fn game_commands_register_like_builtins() {
    use crate::CommandAppExt;
    let mut app = app();
    app.register_command::<Heal>();
    call(
        &mut app,
        "component.set",
        &json!({"entity": "Slime", "component": "Health", "path": "current", "value": 1}),
    )
    .unwrap();
    let healed = call(&mut app, "game.heal", &json!({"entity": "Slime"})).unwrap();
    assert_eq!(healed["current"], 30.0);
}

#[test]
fn stats_and_profile_capture() {
    let mut app = app();
    for _ in 0..3 {
        app.update();
    }
    let frame = call(&mut app, "stats.frame", &Json::Null).unwrap();
    assert_eq!(frame["last_frame"], 3);
    assert_eq!(frame["samples"], 3);
    assert!(
        frame["stages_ms"]["FixedUpdate"].as_f64().is_some(),
        "{frame}"
    );

    let systems = call(&mut app, "stats.systems", &Json::Null).unwrap();
    let names: Vec<&str> = systems["systems"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["name"].as_str().unwrap())
        .collect();
    assert!(names.iter().any(|n| n.ends_with("::drain")), "{names:?}");

    let path = std::env::temp_dir().join(format!("rustengine-capture-{}.json", std::process::id()));
    let reply = send(
        &app,
        "profile.capture",
        json!({"frames": 2, "path": path.display().to_string()}),
    );
    let after = send(&app, "engine.info", Json::Null);
    app.update(); // frame 4: 캡처 시작 (4, 5)
    assert!(reply.lock().unwrap().is_some());
    app.update(); // frame 5
    assert!(after.lock().unwrap().is_none(), "캡처가 끝날 때까지 대기");
    app.update(); // frame 6: 파일 쓰기 → 그다음 engine.info
    assert!(after.lock().unwrap().is_some());
    let trace: Json =
        serde_json::from_str(&engine_platform::fs::read_text(&path).unwrap()).unwrap();
    let events = trace["traceEvents"].as_array().unwrap();
    let frames = events.iter().filter(|e| e["cat"] == "frame").count();
    assert_eq!(frames, 2);
    assert!(
        events
            .iter()
            .any(|e| e["name"].as_str().is_some_and(|n| n.ends_with("::drain")))
    );

    let memory = call(&mut app, "stats.memory", &Json::Null);
    if engine_platform::alloc::stats().is_none() {
        assert_eq!(memory.unwrap_err().code, codes::UNSUPPORTED);
    }
}

#[test]
fn scene_save_and_load_replace() {
    let mut app = app();
    let path = std::env::temp_dir().join(format!(
        "rustengine-scene-cmd-{}.scene.ron",
        std::process::id()
    ));
    let path_text = path.display().to_string();
    call(&mut app, "scene.save", &json!({"path": path_text})).unwrap();
    call(
        &mut app,
        "component.set",
        &json!({"entity": "Slime", "component": "Health", "path": "max", "value": 999}),
    )
    .unwrap();
    // 저장한 씬을 추가로 불러오면 Slime이 둘
    call(&mut app, "scene.load", &json!({"path": path_text})).unwrap();
    let err = call(&mut app, "entity.get", &json!({"entity": "Slime"})).unwrap_err();
    assert_eq!(err.code, codes::AMBIGUOUS_ENTITY);
    // replace: 씬에서 온 엔티티를 지우고 다시 — 원래 Slime(씬 키 없음)은 남고 새 Slime 하나 추가
    let loaded = call(
        &mut app,
        "scene.load",
        &json!({"path": path_text, "replace": true}),
    )
    .unwrap();
    assert_eq!(loaded["removed"], 1);
    assert_eq!(loaded["spawned"], 1);
}

/// 원격 제어 중 재생이 끝나면 멈춘다 (버그가 난 순간의 월드를 조사하도록). 녹화된 `dt`가 그 프레임의 시간이 된다.
#[test]
fn replay_uses_recorded_delta_and_pauses_at_end_under_remote() {
    let mut replayed = self::app();
    if let Some(args) = replayed.world_mut().resource_mut::<AppArgs>() {
        args.remote = Some(0);
    }
    let text = "{\"journal\":2,\"seed\":0,\"clock\":\"real\"}\n\
                {\"frame\":1,\"dt\":0}\n\
                {\"frame\":2,\"dt\":50000}\n\
                {\"frame\":3,\"dt\":10000}\n";
    replayed.insert_resource(Replay::parse(text).unwrap());
    replayed.update();
    replayed.update();
    let time = replayed.world().resource::<Time>().unwrap();
    assert!(
        (time.elapsed_secs() - 0.05).abs() < 1e-9,
        "{}",
        time.elapsed_secs()
    );
    replayed.update();
    assert!(!replayed.world().resource::<Time>().unwrap().is_paused());
    replayed.update(); // 프레임 4 = 마지막 기록 다음
    let time = replayed.world().resource::<Time>().unwrap();
    assert!(time.is_paused(), "재생이 끝나면 멈춘다");
}

/// 원격 제어 중 재생은 녹화된 `engine.exit`를 따르지 않고 끝에서 멈춘다 (조사할 수 있도록).
#[test]
fn replay_under_remote_skips_recorded_exit_and_pauses() {
    let text = "{\"journal\":2,\"seed\":0}\n\
                {\"frame\":2,\"method\":\"engine.exit\",\"params\":null}\n";
    let mut replayed = self::app();
    if let Some(args) = replayed.world_mut().resource_mut::<AppArgs>() {
        args.remote = Some(0);
    }
    replayed.insert_resource(Replay::parse(text).unwrap());
    for _ in 0..3 {
        replayed.update();
    }
    assert_eq!(replayed.exit_status(), None, "녹화된 종료는 건너뛴다");
    assert!(
        replayed.world().resource::<Time>().unwrap().is_paused(),
        "재생이 끝나면 멈춘다"
    );

    // 원격 제어가 아니면 녹화대로 끝난다.
    let mut plain = self::app();
    plain.insert_resource(Replay::parse(text).unwrap());
    for _ in 0..3 {
        plain.update();
    }
    assert!(plain.exit_status().is_some());
}
