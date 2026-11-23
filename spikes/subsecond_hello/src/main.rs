//! subsecond 핫패치 스파이크 (Win11 + MSVC).
//!
//! 실행: `dx serve --hot-patch --platform windows` (이 디렉터리에서)
//! 실행 중에 `tint()`나 `report()`의 본문을 고치고 저장하면, 재시작 없이 반영되는지 확인한다.
//!
//! 엔진 통합 방식(M5 후보): dx 개발 서버에서 받은 패치를 바로 적용하지 않고 큐에 넣었다가,
//! **프레임 시작 지점(First 스테이지)** 에서 적용한다. 시스템 실행 도중 함수 테이블이 바뀌지 않게.

use std::sync::Mutex;
use std::sync::mpsc::{Receiver, channel};

use engine::prelude::*;

/// 핫패치 대상 1: 배경색 계산 (보조 함수 — 시스템이 호출).
fn tint(t: f64) -> (f32, f32, f32) {
    let wave = (0.5 + 0.5 * t.sin()) as f32;
    (0.05, 0.05, 0.10 + 0.25 * wave) // PATCH-MARK: tint
}

/// 시스템: 배경색. 클로저 없이 평범한 함수 (fn 아이템 = 크기 0).
fn animate(world: &mut World) {
    let Some(t) = world.resource::<Time>().map(Time::elapsed_secs) else {
        return;
    };
    let (r, g, b) = tint(t);
    if let Some(color) = world.resource_mut::<ClearColor>() {
        *color = ClearColor { r, g, b };
    }
}

/// 시스템: 1초마다 로그.
fn heartbeat(world: &mut World) {
    let Some(tick) = world.resource::<Time>().map(Time::fixed_tick) else {
        return;
    };
    if tick % 60 == 0 {
        info!(tick, version = "v1", "핫패치 스파이크: 원본 코드"); // PATCH-MARK: heartbeat
    }
}

/// 엔진 통합 방식(M5 후보): 시스템 함수 자체를 HotFn으로 호출한다.
/// 클로저로 감싸면 크기가 8바이트(참조 하나)가 되어 subsecond가 함수 포인터로 오인하고 패치를 무시한다.
fn hot<F>(system: F) -> impl FnMut(&mut World) + Send + 'static
where
    F: FnMut(&mut World) + Copy + Send + 'static,
{
    move |world| subsecond::HotFn::current(system).call((world,))
}

/// dx에서 받은 패치 대기열. 리소스는 Sync여야 해서 Mutex로 감싼다.
struct PatchQueue(Mutex<Receiver<(subsecond::JumpTable, u64)>>);

/// First 스테이지: 대기 중인 패치를 프레임 경계에서 적용한다.
fn apply_pending_patches(world: &mut World) {
    let frame = world.resource::<Time>().map_or(0, Time::frame);
    let Some(queue) = world.resource::<PatchQueue>() else {
        return;
    };
    let pending: Vec<_> = queue.0.lock().map(|rx| rx.try_iter().collect()).unwrap_or_default();
    for (table, build_ms) in pending {
        let started = std::time::Instant::now();
        // SAFETY(스파이크): dx가 현재 프로세스의 ASLR 기준 주소로 링크한 테이블이며,
        // 프레임 경계라서 패치 대상 함수가 실행 중이 아니다.
        match unsafe { subsecond::apply_patch(table) } {
            Ok(()) => info!(
                frame,
                build_ms,
                apply_us = started.elapsed().as_micros() as u64,
                "핫패치 적용"
            ),
            Err(error) => error!(frame, ?error, "핫패치 적용 실패"),
        }
    }
}

fn main() {
    let args = AppArgs::from_env().unwrap_or_default();
    let (tx, rx) = channel();
    // dx 개발 서버에 접속 (dx 밖에서 실행하면 아무것도 하지 않음).
    dioxus_devtools::connect(move |msg| {
        if let dioxus_devtools::DevserverMsg::HotReload(hot) = msg
            && hot.for_pid == Some(std::process::id())
            && let Some(table) = hot.jump_table
        {
            let _ = tx.send((table, hot.ms_elapsed));
        }
    });

    let mut app = App::new();
    app.add_plugins(DefaultPlugins::new(args).title("rustengine — subsecond spike"))
        .insert_resource(PatchQueue(Mutex::new(rx)))
        .add_systems(Stage::First, apply_pending_patches)
        .add_systems(Stage::FixedUpdate, hot(heartbeat))
        .add_systems(Stage::Update, hot(animate));
    std::process::exit(app.run().code());
}
