//! `third_person` 시나리오: 삼각형 메시 지형에서 계단·경사로를 오르고 목표 센서에 들어가며, 카메라는 벽에 막혀 당겨진다.

use std::path::PathBuf;

use engine::prelude::*;
use engine_test::TestApp;
use third_person::{GoalZone, ThirdPersonPlugin};

fn game() -> TestApp {
    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let mut app = TestApp::with_args(
        AppArgs {
            assets,
            ..AppArgs::default()
        },
        |app| {
            app.add_plugins(ThirdPersonPlugin);
        },
    );
    app.step(5);
    app
}

#[test]
fn walking_forward_climbs_the_stairs_and_the_camera_stays_clear_of_the_wall() {
    let mut app = game();
    let camera = app.get::<CameraFollow3d>("Camera");
    assert!(
        camera.cache.blocked && camera.cache.actual < 4.0,
        "뒤 벽에 막혀 당겨짐: {:?}",
        camera.cache
    );
    app.hold(KeyCode::W).step(240);
    let y = app.get::<Transform>("Player").translation.y;
    assert!((y - 1.6).abs() < 0.1, "계단 위 발판 (1.6 m): {y}");
}

#[test]
fn the_ramp_leads_into_the_goal_sensor() {
    let mut app = game();
    if let Some(player) = app.entity("Player")
        && let Some(t) = app.world().get_mut::<Transform>(player)
    {
        t.translation = DVec3::new(6.0, 0.05, 2.0);
    }
    app.hold(KeyCode::W).step(200);
    assert!((app.get::<Transform>("Player").translation.y - 2.0).abs() < 0.1);
    assert_eq!(app.get::<GoalZone>("Goal").reached, 1);
}
