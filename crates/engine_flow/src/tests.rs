use std::path::PathBuf;

use engine_app::{App, AppArgs, ClockMode};
use engine_ecs::{Component, Name};
use engine_reflect::Reflect;
use engine_scene::SceneAppExt;
use engine_time::Time;

use crate::{FlowPlugin, GameState, SaveVersion, SceneChange, SceneFlow, SceneProgress};

#[test]
fn state_changes_on_next_frame_and_enters_once() {
    let mut state = GameState::default();
    state.set("title");
    assert_eq!(state.get(), "", "set은 다음 프레임에");
    state.advance();
    assert!(state.just_entered("title"));
    state.advance();
    assert!(
        state.is("title") && !state.just_entered("title"),
        "들어온 프레임에만"
    );
    state.set("play");
    state.advance();
    assert_eq!((state.get(), state.previous()), ("play", "title"));
    state.set("play");
    state.advance();
    assert!(
        !state.just_entered("play"),
        "같은 상태로 다시 들어가지 않는다"
    );
}

#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
struct Health {
    value: u32,
}

fn write(dir: &std::path::Path, path: &str, text: &str) {
    engine_platform::fs::write_output_file(&dir.join(path), text.as_bytes()).unwrap();
}

fn app(tag: &str) -> (App, PathBuf) {
    let dir = std::env::temp_dir().join(format!("rustengine-flow-{tag}-{}", std::process::id()));
    let mut app = App::new();
    app.insert_resource(AppArgs {
        headless: true,
        assets: dir.join("assets"),
        log_dir: dir.join("logs"),
        journal_dir: dir.join("journal"),
        ..AppArgs::default()
    })
    .set_clock(ClockMode::Fixed(Time::DEFAULT_FIXED_STEP))
    .add_plugins(engine_scene::ScenePlugin)
    .add_plugins(engine_command::CommandPlugin)
    .add_plugins(engine_asset::AssetPlugin)
    .add_plugins(engine_graphics::GraphicsPlugin)
    .add_plugins(FlowPlugin)
    .register_component::<Health>();
    (app, dir)
}

fn named(app: &mut App, name: &str) -> bool {
    app.world_mut().query::<&Name>().any(|n| n.as_str() == name)
}

#[test]
fn faded_background_change_covers_shows_loading_screen_and_reveals_the_new_scene() {
    let (mut app, dir) = app("fade");
    let scene = |name: &str| {
        format!("(format: 1, entities: {{\"{name}\": (components: {{\"Name\": (\"{name}\")}})}})")
    };
    write(&dir, "assets/scenes/a.scene.ron", &scene("A"));
    write(&dir, "assets/scenes/b.scene.ron", &scene("B"));
    write(
        &dir,
        "assets/scenes/loading.scene.ron",
        "(format: 1, entities: {\"loader\": (components: {\"Name\": (\"Loader\"), \"SceneProgress\": ()})})",
    );
    app.world_mut()
        .resource_mut::<SceneFlow>()
        .unwrap()
        .load("scenes/a.scene.ron");
    app.update();
    assert!(named(&mut app, "A"));
    app.world_mut().resource_mut::<SceneFlow>().unwrap().change(
        SceneChange::to("scenes/b.scene.ron")
            .fade(0.2)
            .background(Some("scenes/loading.scene.ron")),
    );
    let mut trace = Vec::new();
    for _ in 0..30 {
        app.update();
        let alpha = app
            .world()
            .resource::<engine_graphics::ScreenFade>()
            .map_or(0.0, |f| f.alpha);
        let progress = app
            .world_mut()
            .query::<&SceneProgress>()
            .next()
            .map(|p| p.progress);
        trace.push((alpha, named(&mut app, "A"), named(&mut app, "B"), progress));
    }
    let covered = trace.iter().position(|t| t.0 >= 1.0).unwrap();
    assert!(
        trace[..covered].iter().all(|t| t.1 && !t.2),
        "덮이기 전에는 옛 씬: {trace:?}"
    );
    assert!((5..=7).contains(&covered), "0.1초에 다 덮임: {covered}");
    let swapped = trace.iter().position(|t| t.2).unwrap();
    assert!(
        swapped > covered && !trace[swapped].1,
        "덮인 뒤 새 씬으로: {trace:?}"
    );
    assert!(
        trace[covered..swapped].iter().any(|t| t.3.is_some()),
        "그동안 로딩 화면이 진행을 받는다"
    );
    let last = trace.last().unwrap();
    assert!(
        last.0 <= 0.0 && last.2 && last.3.is_none(),
        "다시 열리고 로딩 화면은 사라진다: {last:?}"
    );
    assert!(
        app.world()
            .resource::<SceneFlow>()
            .unwrap()
            .loading
            .is_none()
    );
}

#[test]
fn old_saves_are_migrated_and_newer_saves_are_refused() {
    let (mut app, dir) = app("save");
    app.insert_resource(SaveVersion::new(2).migrate(1, |doc| {
        doc.rename_component("Hp", "Health");
        Ok(())
    }));
    write(
        &dir,
        "saves/old.save.ron",
        "(format: 1, entities: {\"hero\": (components: {\"Hp\": (value: 3)}), \"plain\": (components: {\"Health\": ()})})",
    );
    let report = crate::load_slot_report(app.world_mut(), "old").unwrap();
    assert_eq!(
        (report.version, report.migrated, report.entities),
        (1, 1, 2)
    );
    let mut health: Vec<u32> = app
        .world_mut()
        .query::<&Health>()
        .map(|h| h.value)
        .collect();
    health.sort_unstable();
    assert_eq!(health, [0, 3], "`()` = 모든 필드 기본값");

    crate::save_slot(app.world(), "now").unwrap_or_default();
    let text = engine_platform::fs::read_text(&dir.join("saves/now.save.ron")).unwrap();
    assert!(
        text.contains("SaveInfo") && text.contains("version: 2"),
        "{text}"
    );

    write(
        &dir,
        "saves/future.save.ron",
        "(format: 1, entities: {\"__save\": (components: {\"SaveInfo\": (version: 3)})})",
    );
    let error = crate::load_slot_report(app.world_mut(), "future")
        .unwrap_err()
        .to_string();
    assert!(error.contains("더 새 버전"), "{error}");
}

#[test]
fn reloading_a_scene_keeps_one_persistent_entity_per_name() {
    let (mut app, dir) = app("persist");
    write(
        &dir,
        "assets/scenes/title.scene.ron",
        "(format: 1, entities: {\"progress\": (components: {\"Name\": (\"Progress\"), \"Persistent\": (), \"Health\": (value: 1)}), \"menu\": (components: {\"Name\": (\"Menu\")})})",
    );
    for _ in 0..3 {
        if let Some(flow) = app.world_mut().resource_mut::<SceneFlow>() {
            flow.load("scenes/title.scene.ron");
        }
        app.update();
        if let Some(h) = app.world_mut().query::<&mut Health>().next() {
            h.value += 1;
        }
    }
    let kept: Vec<u32> = app
        .world_mut()
        .query::<&Health>()
        .map(|h| h.value)
        .collect();
    assert_eq!(kept, vec![4], "처음 것 하나만 남고 값이 이어진다");
    assert!(named(&mut app, "Menu"));
}
