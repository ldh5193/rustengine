//! dodge 시나리오 테스트: 실제 씬을 헤드리스로 돌려 결과를 확인한다.

use std::path::PathBuf;

use dodge::{DodgePlugin, DodgeSettings, Player};
use engine::prelude::*;
use engine_test::TestApp;

fn game() -> TestApp {
    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    TestApp::with_args(
        AppArgs {
            assets,
            ..AppArgs::default()
        },
        |app| {
            app.add_plugins(DodgePlugin);
        },
    )
}

#[test]
fn ship_moves_right_while_d_is_held() {
    let mut app = game();
    app.step(1);
    let start = app.get::<Transform>("Player").translation.x;
    app.hold(KeyCode::D).step(30);
    let moved = app.get::<Transform>("Player").translation.x - start;
    assert!((43.0..=46.0).contains(&moved), "오른쪽으로 {moved} 이동");
    app.release(KeyCode::D).step(10);
    let after = app.get::<Transform>("Player").translation.x;
    assert!((after - start - moved).abs() < 2.0, "떼면 멈춘다");
}

#[test]
fn flying_up_collects_the_middle_coin() {
    let mut app = game();
    app.step(1);
    app.hold(KeyCode::W).step(80);
    assert_eq!(app.get::<Player>("Player").coins, 1);
    assert!(app.entity("Coin 3").is_none(), "먹은 동전은 사라진다");
}

#[test]
fn invisible_ghost_hits_the_player() {
    let mut app = game();
    app.step(1);
    let ghost = app.get::<Sprite>("Ghost");
    assert!(ghost.color.a < 0.01, "심어 둔 버그: Ghost는 보이지 않는다");
    app.step(60 * 8);
    assert!(app.get::<Player>("Player").hits > 0);
}

#[test]
fn coin_script_animates_the_coins() {
    let mut app = game();
    app.step(1);
    let before = app.get::<Transform>("Coin 1");
    app.step(20);
    let after = app.get::<Transform>("Coin 1");
    assert!(
        (after.scale.x - before.scale.x).abs() > 0.01,
        "Luau 스크립트(scripts/coin.luau)가 크기를 바꾼다: {} → {}",
        before.scale.x,
        after.scale.x
    );
}

fn ui_node(tree: &Json, key: &str) -> Json {
    let found = tree["nodes"]
        .as_array()
        .and_then(|nodes| nodes.iter().find(|n| n["key"] == key))
        .cloned();
    assert!(found.is_some(), "UI 노드 `{key}` 없음: {tree}");
    found.unwrap_or_default()
}

#[test]
fn hud_binds_player_values_and_reset_button_runs_command() {
    let mut app = game();
    app.step(2);
    let tree = app.command("ui.tree", json!({})).unwrap();
    assert_eq!(ui_node(&tree, "hud/coins")["text"], "동전 0");
    assert_eq!(tree["errors"], json!([]), "바인딩 오류 없음");
    let hud = ui_node(&tree, "hud")["rect"].clone();
    assert_eq!(
        (hud[0].as_f64(), hud[1].as_f64()),
        (Some(12.0), Some(12.0)),
        "왼쪽 위 offset"
    );

    {
        let player = app.entity("Player").unwrap();
        let p = app.world().get_mut::<Player>(player).unwrap();
        p.coins = 3;
        p.hits = 5;
    }
    app.step(1);
    let tree = app.command("ui.tree", json!({})).unwrap();
    assert_eq!(ui_node(&tree, "hud/coins")["text"], "동전 3");
    assert_eq!(ui_node(&tree, "hud/hits")["text"], "피격 5 / 10");
    assert_eq!(ui_node(&tree, "hud/damage")["progress"], 0.5);

    let click = app
        .command("ui.click", json!({"node": "hud/reset"}))
        .unwrap();
    assert_eq!(click["button"], true);
    app.step(3);
    assert_eq!(app.get::<Player>("Player").coins, 0);
    let tree = app.command("ui.tree", json!({})).unwrap();
    assert_eq!(tree["last_command"], "hud/reset → dodge.reset: ok");
}

#[test]
fn ship_flipbook_switches_between_idle_and_thrust() {
    let mut app = game();
    app.step(1);
    let frame = |app: &mut TestApp| {
        let s = app
            .command("anim.status", json!({ "entity": "Player" }))
            .unwrap_or_default();
        (
            s["clip"].as_str().unwrap_or_default().to_owned(),
            s["frame"].as_u64(),
        )
    };
    assert_eq!(frame(&mut app), ("idle".to_owned(), Some(0)));
    app.step(16);
    assert_eq!(
        frame(&mut app),
        ("idle".to_owned(), Some(1)),
        "4fps: 15프레임마다"
    );
    assert_eq!(
        app.get::<Sprite>("Player").rect,
        ImageRect::new(16.0, 0.0, 16.0, 16.0)
    );
    app.hold(KeyCode::W).step(1);
    assert_eq!(
        frame(&mut app),
        ("thrust".to_owned(), Some(2)),
        "바꾸면 처음부터"
    );
    app.step(6);
    assert_eq!(frame(&mut app), ("thrust".to_owned(), Some(3)));
    app.release(KeyCode::W).step(1);
    assert_eq!(frame(&mut app), ("idle".to_owned(), Some(0)));
}

#[test]
fn ship_state_machine_plays_hit_once_then_returns() {
    let mut app = game();
    app.step(1);
    let machine = |app: &mut TestApp| {
        app.command("anim.status", json!({ "entity": "Player" }))
            .unwrap_or_default()["machine"]
            .clone()
    };
    app.hold(KeyCode::W).step(2);
    assert_eq!(machine(&mut app)["state"], "thrust", "speed 1 > 0.1");
    app.command("anim.set", json!({ "entity": "Player", "param": "hit" }))
        .unwrap_or_default();
    app.step(1);
    let hit = machine(&mut app);
    assert_eq!(hit["state"], "hit");
    assert_eq!(hit["last_transition"], json!(["thrust", "hit"]));
    assert_eq!(hit["triggers"], json!([]), "트리거는 전이하며 꺼진다");
    app.release(KeyCode::W).step(14);
    assert_eq!(
        machine(&mut app)["state"],
        "hit",
        "4프레임 16fps = 0.25초 동안"
    );
    app.step(3);
    assert_eq!(machine(&mut app)["state"], "idle", "클립이 끝나면 돌아온다");
}

fn titled() -> TestApp {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    TestApp::with_args(
        AppArgs {
            assets: root.join("../../assets"),
            log_dir: std::env::temp_dir().join("dodge-flow-test").join("logs"),
            rest: vec!["--title".to_owned()],
            ..AppArgs::default()
        },
        |app| {
            app.add_plugins(DodgePlugin);
        },
    )
}

fn has_node(app: &mut TestApp, key: &str) -> bool {
    let tree = app.command("ui.tree", json!({})).unwrap_or_default();
    tree["nodes"]
        .as_array()
        .is_some_and(|nodes| nodes.iter().any(|n| n["key"] == key))
}

fn state(app: &mut TestApp) -> String {
    app.command("state.get", json!({})).unwrap_or_default()["current"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

#[test]
fn title_play_over_and_again_through_buttons() {
    let mut app = titled();
    app.step(2);
    assert_eq!(state(&mut app), "title");
    assert!(app.entity("Player").is_none(), "타이틀에는 게임이 없다");
    app.command("ui.click", json!({ "node": "title/start" }))
        .unwrap_or_default();
    app.step(4);
    assert_eq!(state(&mut app), "play");
    assert!(
        app.entity("Player").is_none(),
        "페이드 아웃 중에는 아직 타이틀"
    );
    app.step(50);
    assert!(
        app.entity("Player").is_some(),
        "시작 = 게임 씬 (페이드·로딩 화면 뒤)"
    );
    let player = app
        .entity("Player")
        .map_or_else(String::new, |e| e.to_string());
    app.command(
        "component.set",
        json!({ "entity": player, "component": "Player", "path": "hits", "value": 10 }),
    )
    .unwrap_or_default();
    app.step(3);
    assert_eq!(state(&mut app), "over");
    assert!(has_node(&mut app, "over/again"), "결과 창이 덧붙음");
    app.command("ui.click", json!({ "node": "over/again" }))
        .unwrap_or_default();
    app.step(4);
    assert_eq!(state(&mut app), "play");
    assert_eq!(app.get::<Player>("Player").hits, 0, "다시 = 처음부터");
    assert!(!has_node(&mut app, "over/again"), "결과 창이 빠짐");
}

#[test]
fn save_slot_round_trips_player_values() {
    let mut app = titled();
    app.step(2);
    app.command("state.set", json!({ "name": "play" }))
        .unwrap_or_default();
    app.step(60);
    let player = app
        .entity("Player")
        .map_or_else(String::new, |e| e.to_string());
    app.command(
        "component.set",
        json!({ "entity": player, "component": "Player", "path": "coins", "value": 3 }),
    )
    .unwrap_or_default();
    let written = app
        .command("save.write", json!({ "slot": "t1" }))
        .unwrap_or_default();
    assert_eq!(written["entities"], 2, "Saved가 붙은 Player와 설정");
    app.command(
        "component.set",
        json!({ "entity": player, "component": "Player", "path": "coins", "value": 0 }),
    )
    .unwrap_or_default();
    let read = app.command("save.read", json!({ "slot": "t1" }));
    assert!(read.is_ok(), "{read:?}");
    assert_eq!(app.get::<Player>("Player").coins, 3);
    assert!(app.entity("Flame").is_some(), "자식은 그대로");
    let slots = app.command("save.list", json!({})).unwrap_or_default();
    assert!(slots["slots"].to_string().contains("t1"));
}

fn ui_tree(app: &mut TestApp) -> Json {
    app.command("ui.tree", json!({})).unwrap_or_default()
}

#[test]
fn title_menu_works_with_keys_text_input_and_scroll() {
    let mut app = titled();
    app.step(3);
    assert_eq!(
        ui_tree(&mut app)["focused"],
        "title/start",
        "첫 버튼에 포커스"
    );

    app.command(
        "ui.type",
        json!({ "node": "title/name_input", "text": "로봇", "submit": true }),
    )
    .unwrap_or_default();
    app.step(3);
    assert_eq!(
        ui_node(&ui_tree(&mut app), "title/hello")["text"],
        "어서 와요, 로봇"
    );

    let help = ui_node(&ui_tree(&mut app), "title/help");
    let first = |app: &mut TestApp| ui_node(&ui_tree(app), "title/help/1")["rect"][1].as_f64();
    let top = first(&mut app);
    let rect = &help["rect"];
    let center = |i: usize| {
        rect[i].as_f64().unwrap_or_default() + rect[i + 2].as_f64().unwrap_or_default() / 2.0
    };
    app.command(
        "input.mouse",
        json!({ "x": center(0), "y": center(1), "wheel": -1.0 }),
    )
    .unwrap_or_default();
    app.step(2);
    let scrolled = first(&mut app);
    assert!(
        scrolled < top && ui_node(&ui_tree(&mut app), "title/help/1")["clip"].is_array(),
        "휠로 내려가고 잘린다: {top:?} → {scrolled:?}"
    );

    app.tap(KeyCode::ArrowDown).step(1);
    assert_eq!(
        ui_tree(&mut app)["focused"],
        "title/start",
        "글자 칸에서 아래 = 시작"
    );
    app.tap(KeyCode::Enter).step(3);
    assert_eq!(state(&mut app), "play", "Enter = 포커스 버튼 누름");
}

#[test]
fn settings_menu_controls_write_game_values_and_carry_into_play() {
    let mut app = titled();
    app.step(3);
    let rect = ui_node(&ui_tree(&mut app), "title/settings/volume/slider")["rect"].clone();
    let r = |i: usize| rect[i].as_f64().unwrap_or_default();
    app.command(
        "input.mouse",
        json!({ "x": r(0) + r(2) * 0.25, "y": r(1) + r(3) * 0.5, "button": "Left" }),
    )
    .unwrap_or_default();
    app.step(3);
    assert!(
        (app.get::<DodgeSettings>("Settings").volume_db + 30.0).abs() < 1.01,
        "슬라이더 25% 클릭 = -30dB: {:?}",
        app.get::<DodgeSettings>("Settings")
    );

    app.command(
        "ui.focus",
        json!({ "node": "title/settings/difficulty/dropdown" }),
    )
    .unwrap_or_default();
    app.tap(KeyCode::Enter).step(2);
    assert_eq!(
        ui_tree(&mut app)["open"],
        "title/settings/difficulty/dropdown"
    );
    app.tap(KeyCode::ArrowUp).step(1);
    app.tap(KeyCode::Enter).step(2);
    assert_eq!(
        app.get::<DodgeSettings>("Settings").difficulty,
        0,
        "보통 → 위 = 쉬움"
    );

    app.command("ui.click", json!({ "node": "title/settings/shake/toggle" }))
        .unwrap_or_default();
    app.step(3);
    assert!(!app.get::<DodgeSettings>("Settings").shake);

    app.command("ui.click", json!({ "node": "title/start" }))
        .unwrap_or_default();
    app.step(4);
    assert_eq!(state(&mut app), "play");
    let kept = app.get::<DodgeSettings>("Settings");
    assert_eq!(
        (kept.difficulty, kept.shake),
        (0, false),
        "설정이 게임 씬까지 남는다"
    );
}
