//! dodge 시나리오 테스트: 실제 씬을 헤드리스로 돌리고, 키 입력을 넣고, 결과를 확인한다.
//! (UE의 Functional Test처럼 "게임을 플레이해 보는" 테스트 — 프레임 단위로 결정적)

use std::path::PathBuf;

use dodge::{DodgePlugin, Player};
use engine::prelude::*;
use engine_test::TestApp;

fn game() -> TestApp {
    // 테스트는 패키지 폴더에서 돌므로 저장소의 assets를 가리킨다.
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
    app.step(1); // 씬 로드
    let start = app.get::<Transform>("Player").translation.x;
    app.hold(KeyCode::D).step(30);
    let moved = app.get::<Transform>("Player").translation.x - start;
    // 90 단위/초 × 0.5초 = 45 (첫 프레임 입력 반영 지연 1프레임 → 44.x)
    assert!((43.0..=46.0).contains(&moved), "오른쪽으로 {moved} 이동");
    app.release(KeyCode::D).step(10);
    let after = app.get::<Transform>("Player").translation.x;
    assert!((after - start - moved).abs() < 2.0, "떼면 멈춘다");
}

#[test]
fn flying_up_collects_the_middle_coin() {
    let mut app = game();
    app.step(1);
    assert_eq!(app.get::<Player>("Player").coins, 0);
    app.hold(KeyCode::W).step(80); // (0,-60) → (0,40)의 동전 3까지 100단위 ≈ 67프레임
    assert_eq!(app.get::<Player>("Player").coins, 1);
    assert!(app.entity("Coin 3").is_none(), "먹은 동전은 사라진다");
}

#[test]
fn invisible_ghost_hits_the_player() {
    let mut app = game();
    app.step(1);
    let ghost = app.get::<Sprite>("Ghost");
    assert!(ghost.color.a < 0.01, "심어 둔 버그: Ghost는 보이지 않는다");
    app.step(60 * 8); // 가만히 있으면 추적자가 와서 때린다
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
    assert!(
        (after.translation.x - before.translation.x).abs() < 1e-9,
        "스크립트가 건드리지 않은 위치는 그대로"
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
    app.step(2); // 씬 로드 → 배치
    let tree = app.command("ui.tree", json!({})).unwrap();
    assert_eq!(ui_node(&tree, "hud/coins")["text"], "동전 0");
    assert_eq!(tree["errors"], json!([]), "바인딩 오류 없음");
    let hud = ui_node(&tree, "hud")["rect"].clone();
    assert_eq!(
        (hud[0].as_f64(), hud[1].as_f64()),
        (Some(12.0), Some(12.0)),
        "왼쪽 위 offset"
    );

    // 값이 바뀌면 다음 배치에서 글자·막대가 따라온다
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

    // 버튼 클릭 = 합성 마우스 (누름 다음 프레임, 뗌 그다음 프레임) → dodge.reset
    let click = app
        .command("ui.click", json!({"node": "hud/reset"}))
        .unwrap();
    assert_eq!(click["button"], true);
    app.step(3);
    assert_eq!(app.get::<Player>("Player").coins, 0);
    let tree = app.command("ui.tree", json!({})).unwrap();
    assert_eq!(tree["last_command"], "hud/reset → dodge.reset: ok");
    assert_eq!(ui_node(&tree, "hud/coins")["text"], "동전 0");
}
