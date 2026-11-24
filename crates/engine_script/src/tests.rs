use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use engine_app::{App, AppArgs, ClockMode};
use engine_asset::AssetRef;
use engine_command::{CommandRegistry, Source};
use engine_ecs::{Entity, Name};
use engine_reflect::Value;
use engine_time::Time;
use engine_transform::Transform;
use serde_json::json;

use crate::{Script, ScriptPlugin, ScriptRuntime};

static NEXT: AtomicU32 = AtomicU32::new(0);

/// 테스트마다 따로 쓰는 에셋 폴더.
fn temp_assets() -> PathBuf {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir()
        .join(format!("rustengine-script-{}-{n}", std::process::id()))
        .join("assets")
}

fn write(root: &std::path::Path, path: &str, text: &str) {
    engine_platform::fs::write_output_file(&root.join(path), text.as_bytes()).unwrap();
}

/// 스크립트 하나를 붙인 엔티티가 있는 헤드리스 앱.
fn app_with(script: &str) -> (App, Entity, PathBuf) {
    let root = temp_assets();
    write(&root, "scripts/test.luau", script);
    let args = AppArgs {
        headless: true,
        assets: root.clone(),
        journal_dir: root.join("../journal"),
        ..AppArgs::default()
    };
    let mut app = App::new();
    app.insert_resource(args)
        .set_clock(ClockMode::Fixed(Time::DEFAULT_FIXED_STEP))
        .add_plugins(engine_scene::ScenePlugin)
        .add_plugins(engine_command::CommandPlugin)
        .add_plugins(engine_transform::TransformPlugin)
        .add_plugins(engine_input::InputPlugin)
        .add_plugins(engine_asset::AssetPlugin)
        .add_plugins(ScriptPlugin);
    let entity = app.world_mut().spawn((
        Name::new("Thing"),
        Transform::default(),
        Script {
            source: AssetRef::path("scripts/test.luau"),
        },
    ));
    (app, entity, root)
}

fn x(app: &App, entity: Entity) -> f64 {
    app.world().get::<Transform>(entity).unwrap().translation.x
}

fn command(app: &mut App, method: &str, params: serde_json::Value) -> serde_json::Value {
    let world = app.world_mut();
    let registry = world.remove_resource::<CommandRegistry>().unwrap();
    let result = registry.execute(world, Source::Local, method, &params);
    world.insert_resource(registry);
    result.unwrap_or_else(|e| panic!("{method}: {e:?}"))
}

#[test]
fn script_reads_and_writes_components_and_keeps_state() {
    let (mut app, thing, _) = app_with(
        r"
        local M = {}
        function M.on_start(self)
            self.count = 0
            self.Transform.translation.y = 7
        end
        function M.on_update(self, dt)
            self.count += 1
            self.Transform.translation.x = self.count
            self.Transform.scale.x = 2
        end
        return M
        ",
    );
    app.update();
    app.update();
    app.update();
    let t = *app.world().get::<Transform>(thing).unwrap();
    assert!(
        (t.translation.x - 3.0).abs() < 1e-9,
        "on_update 3번, 상태 유지: {t:?}"
    );
    assert!((t.translation.y - 7.0).abs() < 1e-9, "on_start는 한 번");
    assert!((t.scale.x - 2.0).abs() < 1e-6);
    assert!(
        (t.scale.y - 1.0).abs() < 1e-6,
        "건드리지 않은 필드는 그대로"
    );
}

#[test]
fn reload_swaps_code_but_keeps_entity_state() {
    let (mut app, thing, root) = app_with(
        "local M = {} function M.on_update(self) self.n = (self.n or 0) + 1 self.Transform.translation.x = self.n end return M",
    );
    app.update();
    app.update();
    assert!((x(&app, thing) - 2.0).abs() < 1e-9);
    write(
        &root,
        "scripts/test.luau",
        "local M = {} function M.on_update(self) self.n = (self.n or 0) + 1 self.Transform.translation.x = self.n * 100 end return M",
    );
    let reply = command(&mut app, "script.reload", json!({}));
    assert_eq!(reply["reloaded"], 1);
    app.update();
    assert!(
        (x(&app, thing) - 300.0).abs() < 1e-9,
        "새 코드 + 이전 상태 n=2 → 3*100: {}",
        x(&app, thing)
    );
    let list = command(&mut app, "script.list", json!({}));
    assert_eq!(list["scripts"][0]["version"], 2);
}

#[test]
fn compile_error_keeps_previous_version_and_runtime_error_halts_only_that_script() {
    let (mut app, thing, root) = app_with(
        "local M = {} function M.on_update(self) self.Transform.translation.x += 1 end return M",
    );
    app.update();
    write(
        &root,
        "scripts/test.luau",
        "local M = {} function M.on_update(self) oops( end return M",
    );
    let reply = command(&mut app, "script.reload", json!({}));
    let error = reply["errors"][0]["error"].as_str().unwrap();
    assert!(error.contains("scripts/test.luau:1"), "파일:줄 → {error}");
    app.update();
    assert!(
        (x(&app, thing) - 2.0).abs() < 1e-9,
        "이전 버전으로 계속 실행"
    );

    write(
        &root,
        "scripts/test.luau",
        "local M = {} function M.on_update(self) self.Transform.translation.x = 50 local t = nil t.x = 1 end return M",
    );
    command(&mut app, "script.reload", json!({}));
    app.update();
    assert!(
        (x(&app, thing) - 2.0).abs() < 1e-9,
        "오류가 난 호출의 쓰기는 버린다: {}",
        x(&app, thing)
    );
    let list = command(&mut app, "script.list", json!({}));
    assert_eq!(list["scripts"][0]["status"], "error");
    app.update(); // 멈춘 스크립트는 다시 돌지 않는다 (패닉·스팸 없음)
}

#[test]
fn infinite_loop_is_interrupted() {
    let (mut app, _, _) =
        app_with("local M = {} function M.on_update(self) while true do end end return M");
    let started = std::time::Instant::now();
    app.update();
    assert!(started.elapsed().as_secs() < 5, "중단되어야 한다");
    let list = command(&mut app, "script.list", json!({}));
    let error = list["scripts"][0]["error"].as_str().unwrap();
    assert!(error.contains("무한 루프"), "{error}");
}

#[test]
fn wrong_type_reports_field_path() {
    let (mut app, _, _) = app_with(
        "local M = {} function M.on_update(self) self.Transform.translation.x = \"far\" end return M",
    );
    app.update();
    let list = command(&mut app, "script.list", json!({}));
    let error = list["scripts"][0]["error"].as_str().unwrap();
    assert!(
        error.contains("Transform.translation.x") && error.contains("number"),
        "{error}"
    );
}

#[test]
fn eval_reads_writes_and_spawns() {
    let (mut app, thing, _) = app_with("return {}");
    app.update();
    let reply = command(
        &mut app,
        "script.eval",
        json!({ "code": "local t = world.find('Thing') t.Transform.translation.x = 42 return t.Transform.translation.x" }),
    );
    assert_eq!(reply["result"], 42.0);
    assert!((x(&app, thing) - 42.0).abs() < 1e-9, "eval의 쓰기도 반영");

    let reply = command(
        &mut app,
        "script.eval",
        json!({ "code": "local e = world.spawn({ Name = 'Bullet', Transform = { translation = { x = 5 } } }) return { id = e.id, n = #world.each('Transform') }" }),
    );
    assert_eq!(reply["result"]["n"], 2.0);
    let bullet = engine_command::resolve_entity(app.world_mut(), "Bullet").unwrap();
    assert!((x(&app, bullet) - 5.0).abs() < 1e-9);
    assert!(
        (app.world().get::<Transform>(bullet).unwrap().scale.y - 1.0).abs() < 1e-6,
        "spawn에서 빠진 필드는 기본값"
    );

    let err = {
        let world = app.world_mut();
        let registry = world.remove_resource::<CommandRegistry>().unwrap();
        let r = registry.execute(
            world,
            Source::Local,
            "script.eval",
            &json!({ "code": "return nope.x" }),
        );
        world.insert_resource(registry);
        r.unwrap_err()
    };
    assert_eq!(err.code, "SCRIPT_ERROR");
    assert!(err.message.contains("eval:1"), "{}", err.message);
}

#[test]
fn sandbox_blocks_os_and_global_tampering() {
    let (mut app, _, _) = app_with("return {}");
    app.update();
    for code in [
        "return os.execute('x')",
        "return io.open('x')",
        "world.find = nil",
    ] {
        let world = app.world_mut();
        let registry = world.remove_resource::<CommandRegistry>().unwrap();
        let r = registry.execute(
            world,
            Source::Local,
            "script.eval",
            &json!({ "code": code }),
        );
        world.insert_resource(registry);
        assert!(r.is_err(), "{code}는 막혀야 한다");
    }
}

#[test]
fn check_and_types() {
    let (mut app, _, root) = app_with("return {}");
    write(&root, "scripts/broken.luau", "local x = = 1");
    let reply = command(&mut app, "script.check", json!({}));
    assert_eq!(reply["checked"], 1, "색인은 시작 시점 기준");
    let types = crate::types::definitions(
        app.world()
            .resource::<engine_scene::TypeRegistry>()
            .unwrap(),
    );
    assert!(types.contains("type Transform = {"), "{types}");
    assert!(types.contains("translation: DVec3,"), "{types}");
    assert!(types.contains("\tTransform: Transform?,"), "{types}");
    assert!(
        types.contains("source: Asset,"),
        "Script 컴포넌트의 에셋 필드: {types}"
    );
    assert!(crate::types::compile_check("a.luau", "local x = = 1").is_err());
    assert!(crate::types::compile_check("a.luau", "local x = 1").is_ok());
}

#[test]
fn conversion_round_trips_through_template() {
    let runtime = ScriptRuntime::new().unwrap();
    let lua = &runtime.vm.lua;
    let template = Value::Struct(vec![
        ("a".to_owned(), Value::F32(1.5)),
        ("b".to_owned(), Value::Option(None)),
        (
            "c".to_owned(),
            Value::Enum {
                variant: "Idle".to_owned(),
                data: Box::new(Value::Unit),
            },
        ),
        (
            "d".to_owned(),
            Value::Tuple(vec![Value::String("x".to_owned())]),
        ),
    ]);
    let lua_value = crate::convert::to_lua(lua, &template).unwrap();
    let back = crate::convert::from_lua(&lua_value, &template, "").unwrap();
    assert_eq!(back, template);
}

#[test]
fn wait_and_task_spawn_follow_game_time() {
    let (mut app, thing, _) = app_with(
        r"
        local M = {}
        function M.on_start(self)
            self.Transform.translation.x = 1
            wait(0.5)
            self.Transform.translation.x = 2
            task.spawn(function()
                wait(0.25)
                self.Transform.translation.y = 9
            end)
            wait(0.5)
            self.Transform.translation.x = 3
        end
        return M
        ",
    );
    for _ in 0..10 {
        app.update();
    }
    assert!((x(&app, thing) - 1.0).abs() < 1e-9, "wait 중에는 멈춰 있다");
    for _ in 0..30 {
        app.update();
    }
    assert!((x(&app, thing) - 2.0).abs() < 1e-9, "0.5초 뒤 이어서 실행");
    assert!(
        app.world()
            .get::<Transform>(thing)
            .unwrap()
            .translation
            .y
            .abs()
            < 1e-9
    );
    for _ in 0..40 {
        app.update();
    }
    let t = app.world().get::<Transform>(thing).unwrap();
    assert!((t.translation.x - 3.0).abs() < 1e-9);
    assert!(
        (t.translation.y - 9.0).abs() < 1e-9,
        "task.spawn도 기다렸다 실행"
    );
}

#[test]
fn wait_outside_coroutine_is_a_clear_error() {
    let (mut app, _, _) = app_with(
        r"
        local M = {}
        function M.on_update(self, dt)
            wait(1)
        end
        return M
        ",
    );
    app.update();
    let list = command(&mut app, "script.list", json!({}));
    let error = list["scripts"][0]["error"].as_str().unwrap_or_default();
    assert!(error.contains("on_start나 task.spawn"), "{list}");
}
