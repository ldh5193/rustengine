//! 경비병 시나리오: 비헤이비어 트리가 순찰 → 추격 → 잡기, 놓치면 조사 → 순찰로 돌아가는지.

use std::path::PathBuf;

use engine::prelude::*;
use engine_test::TestApp;
use guard::{Caught, GUARD_START, GuardPlugin, PLAYER_START, Player, TREE};
use serde_json::json;

fn app() -> TestApp {
    let args = AppArgs {
        // 테스트는 패키지 폴더에서 돌므로 저장소의 assets를 가리킨다.
        assets: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets"),
        ..AppArgs::default()
    };
    TestApp::with_args(args, |app| {
        app.add_plugins(GuardPlugin);
    })
}

fn status(app: &mut TestApp) -> serde_json::Value {
    app.command("bt.status", json!({ "entity": "Guard" }))
        .unwrap_or_else(|e| json!({ "command_error": format!("{e:?}") }))
}

fn leaf(app: &mut TestApp) -> String {
    status(app)["leaf"].as_str().unwrap_or_default().to_owned()
}

fn place_player(app: &mut TestApp, at: DVec2) {
    let player = app.entity("Player");
    if let Some(t) = player.and_then(|p| app.world().get_mut::<Transform>(p)) {
        t.translation = at.extend(1.0);
    }
}

fn guard_pos(app: &mut TestApp) -> DVec2 {
    app.get::<Transform>("Guard").translation.truncate()
}

/// 다음 `frames` 동안 잎이 `want`가 되는 첫 프레임 수.
fn until_leaf(app: &mut TestApp, want: &str, frames: u32) -> Option<u32> {
    (1..=frames).find(|_| {
        app.step(1);
        leaf(app) == want
    })
}

#[test]
fn graph_file_passes_check() {
    let mut app = app();
    app.step(1);
    let report = app
        .command("graph.check", json!({ "path": TREE }))
        .unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(report["errors"], 0, "{report:#}");
    assert_eq!(report["files"][0]["issues"], json!([]), "{report:#}");
}

#[test]
fn patrols_between_waypoints() {
    let mut app = app();
    app.step(2);
    let s = status(&mut app);
    assert_eq!(s["error"], serde_json::Value::Null, "{s:#}");
    assert_eq!(s["leaf"], "walk", "처음에는 순찰 지점으로 걸어감: {s:#}");
    assert_eq!(s["active"], json!(["root", "main", "patrol", "walk"]));
    assert_eq!(s["blackboard"]["patrol_point"], json!([350.0, -180.0]));
    // 70/초로 700 거리 → 10초 + 도착 후 1초 대기
    app.step(60 * 10 + 10);
    assert_eq!(leaf(&mut app), "pause");
    assert!(
        (guard_pos(&mut app) - DVec2::new(346.0, -180.0)).length() < 1.0,
        "{:?}",
        guard_pos(&mut app)
    );
    app.step(60);
    assert_eq!(
        status(&mut app)["blackboard"]["patrol_point"],
        json!([350.0, 180.0]),
        "다음 지점"
    );
}

#[test]
fn chases_and_catches_player_in_sight() {
    let mut app = app();
    app.step(30);
    // 경비병 앞(동쪽) 150에 플레이어
    let at = guard_pos(&mut app) + DVec2::new(150.0, 0.0);
    place_player(&mut app, at);
    let frames = until_leaf(&mut app, "follow", 5)
        .unwrap_or_else(|| panic!("추격 안 함: {:#}", status(&mut app)));
    assert!(
        frames <= 2,
        "감지 → 다음 틱에 추격 (LowerPriority abort): {frames}프레임"
    );
    let s = status(&mut app);
    assert_eq!(s["nodes"]["walk"], "aborted", "순찰이 중단됨: {s:#}");
    let history: Vec<&str> = s["history"].as_array().map_or_else(Vec::new, |h| {
        h.iter().filter_map(|t| t["to"].as_str()).collect()
    });
    assert_eq!(history.last(), Some(&"follow"));
    // 서 있는 플레이어를 150/초로 따라가 잡는다 (약 0.85초)
    app.step(70);
    assert_eq!(
        *app.world().resource::<Caught>().unwrap_or(&Caught(0)),
        Caught(1)
    );
    assert_eq!(
        app.get::<Transform>("Player").translation.truncate(),
        PLAYER_START,
        "잡히면 시작 위치로"
    );
}

#[test]
fn investigates_last_seen_then_returns_to_patrol() {
    let mut app = app();
    app.step(30);
    let seen_at = guard_pos(&mut app) + DVec2::new(180.0, 40.0);
    place_player(&mut app, seen_at);
    until_leaf(&mut app, "follow", 5).unwrap_or_else(|| panic!("추격 안 함"));
    // 시야 밖으로 순간 이동 → 추격 중단(Self abort) → 마지막으로 본 곳으로
    place_player(&mut app, DVec2::new(600.0, 330.0));
    app.step(2);
    let s = status(&mut app);
    assert_eq!(s["leaf"], "go_look", "{s:#}");
    assert_eq!(s["nodes"]["follow"], "aborted");
    let clue = s["blackboard"]["last_seen"].clone();
    assert!(clue.is_array(), "{s:#}");
    until_leaf(&mut app, "look_around", 200)
        .unwrap_or_else(|| panic!("두리번 안 함: {:#}", status(&mut app)));
    assert!(status(&mut app)["blackboard"]["target"].is_null());
    // 2초 두리번 → 기억 지우고 순찰
    let back = until_leaf(&mut app, "walk", 200)
        .unwrap_or_else(|| panic!("순찰 복귀 안 함: {:#}", status(&mut app)));
    assert!(
        (110..=130).contains(&back),
        "두리번 2초 ≈ 120프레임: {back}"
    );
    assert!(
        status(&mut app)["blackboard"]["last_seen"].is_null(),
        "조사가 끝나면 last_seen을 지움"
    );
    assert_eq!(
        *app.world().resource::<Caught>().unwrap_or(&Caught(0)),
        Caught(0)
    );
}

#[test]
fn guard_does_not_see_behind_back() {
    let mut app = app();
    app.step(30);
    // 동쪽을 보고 걷는 중: 서쪽 100 뒤 (소리 반경 45 밖)
    let at = guard_pos(&mut app) + DVec2::new(-100.0, 0.0);
    place_player(&mut app, at);
    app.step(10);
    assert_eq!(leaf(&mut app), "walk");
    let _ = (GUARD_START, Player);
}
