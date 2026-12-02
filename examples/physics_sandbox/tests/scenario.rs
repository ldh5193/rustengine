//! 샌드박스 시나리오: 실제 레벨을 헤드리스로 10초 돌린다.

use engine::physics::{PhysicsWorld, SleepState};
use engine::prelude::*;
use engine_test::TestApp;
use physics_sandbox::{BOX, FLOOR_Y, SandboxPlugin};

fn sandbox() -> TestApp {
    TestApp::new(|app| {
        app.add_plugins(SandboxPlugin::default());
    })
}

#[test]
fn stack_and_pyramid_stand_and_sleep() {
    let mut app = sandbox();
    app.step(600);
    let box_size = f64::from(BOX);
    let top = app.get::<Transform>("Stack9").translation;
    assert!(
        (top.x + 350.0).abs() < 1.0,
        "맨 위 상자가 옆으로 밀림: {top}"
    );
    let expected = FLOOR_Y + box_size * 9.5;
    assert!(
        (top.y - expected).abs() < 3.0,
        "맨 위 높이 {} (기대 {expected})",
        top.y
    );
    let peak = app.get::<Transform>("Pyramid4_0").translation;
    assert!((peak.x + 100.0).abs() < 1.0, "피라미드 꼭대기: {peak}");
    assert!(app.get::<SleepState>("Stack9").asleep);
    assert!(app.get::<SleepState>("Pyramid4_0").asleep);
}

#[test]
fn rider_follows_elevator_and_ball_rolls_down() {
    let mut app = sandbox();
    for _ in 0..6 {
        app.step(30);
        let platform = app.get::<Transform>("Elevator").translation;
        let rider = app.get::<Transform>("Rider").translation;
        assert!(
            (rider.y - (platform.y + 16.0)).abs() < 2.0,
            "발판 {platform} / 상자 {rider}"
        );
    }
    app.step(300);
    let ball = app.get::<Transform>("Ball").translation;
    assert!(ball.y < FLOOR_Y + 12.0, "공이 바닥까지: {ball}");
    assert!(ball.x < 330.0, "경사면 아래쪽으로 굴러감: {ball}");
    let awake = app
        .world()
        .resource::<PhysicsWorld>()
        .map_or(0, PhysicsWorld::awake_bodies);
    assert!(awake >= 1, "발판 위 상자는 계속 깨어 있다");
}
