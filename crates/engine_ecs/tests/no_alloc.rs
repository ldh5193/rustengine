//! 코딩 표준 §8: 매 프레임 경로에서 힙 할당 금지 — 시스템 매개변수 실행도 예외가 아니다.
//!
//! 할당 횟수는 전역 집계라 다른 테스트와 함께 돌면 섞인다. 그래서 별도 테스트 바이너리로 두고,
//! 이 파일 안의 테스트도 잠금으로 하나씩 돈다.

use engine_ecs::system::IntoSystem;
use engine_ecs::{Component, Query, Res, World};

struct Pos(f32);
impl Component for Pos {}
struct Vel(f32);
impl Component for Vel {}
struct Frozen;
impl Component for Frozen {}
struct Dt(f32);

/// 이 파일의 테스트를 하나씩 돌리기 위한 잠금.
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn movement(dt: Res<Dt>, mut q: Query<(&mut Pos, &Vel)>, frozen: Query<&Frozen>) {
    for (pos, vel) in &mut q {
        pos.0 += vel.0 * dt.0;
    }
    assert_eq!(frozen.count(), 34);
}

#[test]
fn param_systems_do_not_allocate_after_warmup() {
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut world = World::new();
    world.insert_resource(Dt(0.1));
    for i in 0..100 {
        world.spawn((Pos(0.0), Vel(1.0)));
        if i % 3 == 0 {
            world.spawn((Pos(0.0), Vel(1.0), Frozen));
        }
    }
    let mut system = movement.into_system(&mut world);
    (system.run)(&mut world); // 첫 실행: 버퍼 확보
    let before = engine_platform::alloc::thread_allocations().unwrap();
    for _ in 0..10 {
        (system.run)(&mut world);
    }
    let after = engine_platform::alloc::thread_allocations().unwrap();
    assert_eq!(
        after - before,
        0,
        "워밍업 뒤 시스템 실행 10회에서 힙 할당이 일어났습니다"
    );
}

/// 독점 시스템이 쓰는 `world.query()`도 (열 8개 이하면) 할당하지 않는다.
#[test]
fn world_query_does_not_allocate() {
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut world = World::new();
    for _ in 0..10 {
        world.spawn((Pos(0.0), Vel(1.0)));
    }
    let _ = world.query::<(&mut Pos, &Vel)>().count(); // 워밍업
    let before = engine_platform::alloc::thread_allocations().unwrap();
    for _ in 0..10 {
        for (pos, vel) in world.query::<(&mut Pos, &Vel)>() {
            pos.0 += vel.0;
        }
    }
    let after = engine_platform::alloc::thread_allocations().unwrap();
    assert_eq!(after - before, 0);
}
