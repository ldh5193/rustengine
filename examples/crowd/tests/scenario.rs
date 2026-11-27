//! 크라우드 시나리오: 병렬로 돌려도 `--threads 1`과 비트 단위로 같고, 배치가 의도대로 묶인다.

use crowd::{Agent, CrowdPlugin, HALF, HeatField};
use engine::prelude::*;
use engine_test::TestApp;

fn crowd(threads: usize) -> TestApp {
    let args = AppArgs {
        threads,
        ..AppArgs::default()
    };
    TestApp::with_args(args, |app| {
        app.add_plugins(CrowdPlugin { agents: 3000 });
    })
}

/// 에이전트 위치(비트)와 열 격자(비트).
fn state(app: &mut TestApp) -> (Vec<(u32, u64, u64)>, Vec<u32>) {
    let mut agents: Vec<(u32, u64, u64)> = app
        .world()
        .query::<(Entity, &Transform, &Agent)>()
        .map(|(e, t, _)| {
            (
                e.index(),
                t.translation.x.to_bits(),
                t.translation.y.to_bits(),
            )
        })
        .collect();
    agents.sort_unstable();
    let heat = app
        .world()
        .resource::<HeatField>()
        .map_or_else(Vec::new, |h| h.cells.iter().map(|c| c.to_bits()).collect());
    (agents, heat)
}

/// 완료 기준 1: 병렬 실행 결과 = 순차 실행 결과 (비트 단위).
#[test]
fn many_threads_match_one_thread_bit_for_bit() {
    let mut one = crowd(1);
    one.step(60);
    let mut many = crowd(4);
    many.step(60);
    let (a, b) = (state(&mut one), state(&mut many));
    assert_eq!(a.0.len(), 3000);
    assert!(a == b, "스레드 수에 따라 결과가 달라짐");
    // 실행 중에 바꿔도 같다 (jobs.threads).
    let mut switched = crowd(4);
    switched.step(30);
    switched
        .command("jobs.threads", json!({ "threads": 1 }))
        .unwrap();
    switched.step(30);
    assert!(
        state(&mut switched) == a,
        "도중에 스레드 수를 바꿔도 같아야 함"
    );
}

/// 완료 기준 4: `steer` ‖ `diffuse_heat`, `integrate` ‖ `tint`가 같은 배치. 나뉜 이유가 보인다.
#[test]
fn schedule_groups_independent_systems() {
    let mut app = crowd(4);
    app.step(3);
    let schedule = app
        .command("stats.schedule", json!({ "stage": "Update" }))
        .unwrap();
    let batches = schedule["stages"][0]["batches"].as_array().unwrap();
    let names: Vec<Vec<String>> = batches
        .iter()
        .map(|b| {
            b["systems"]
                .as_array()
                .unwrap()
                .iter()
                .map(|s| {
                    s["name"]
                        .as_str()
                        .unwrap()
                        .rsplit("::")
                        .next()
                        .unwrap()
                        .to_owned()
                })
                .collect()
        })
        .collect();
    let together = |a: &str, b: &str| {
        names
            .iter()
            .any(|n| n.iter().any(|x| x == a) && n.iter().any(|x| x == b))
    };
    assert!(together("steer", "diffuse_heat"), "{names:?}");
    assert!(together("integrate", "tint"), "{names:?}");
    let integrate = batches
        .iter()
        .find(|b| {
            b["systems"][0]["name"]
                .as_str()
                .unwrap()
                .ends_with("integrate")
        })
        .unwrap();
    let why = integrate["split_reason"].as_str().unwrap();
    assert!(why.contains("Transform") && why.contains("steer"), "{why}");
    // 같은 배치 시스템은 워커에서 돈다.
    let steer = batches
        .iter()
        .flat_map(|b| b["systems"].as_array().unwrap())
        .find(|s| s["name"].as_str().unwrap().ends_with("steer"))
        .unwrap();
    assert!(
        steer["thread"].as_str().unwrap().starts_with("worker-"),
        "{steer}"
    );
}

/// 에이전트는 움직이고 화면 안에 머문다, 열이 쌓인다.
#[test]
fn agents_flow_and_leave_heat() {
    let mut app = crowd(0);
    app.step(1);
    let (before, _) = state(&mut app);
    app.step(120);
    let (after, _) = state(&mut app);
    let moved = before
        .iter()
        .zip(&after)
        .filter(|(a, b)| a.1 != b.1 || a.2 != b.2)
        .count();
    assert!(moved > 2900, "움직인 에이전트 {moved}");
    let inside = app.world().query::<(&Transform, &Agent)>().all(|(t, _)| {
        t.translation.x.abs() <= f64::from(HALF.x) && t.translation.y.abs() <= f64::from(HALF.y)
    });
    assert!(inside);
    let heat = app
        .world()
        .resource::<HeatField>()
        .map_or(0.0, HeatField::total);
    assert!(heat > 1000.0, "열 {heat}");
}
