//! 시스템 실행이 힙 할당을 하지 않는지 검사 (전역 집계라 별도 바이너리에서 하나씩 돈다).

use engine_ecs::system::IntoSystem;
use engine_ecs::{Component, Query, Res, World};

struct Pos(f32);
impl Component for Pos {}
struct Vel(f32);
impl Component for Vel {}
struct Frozen;
impl Component for Frozen {}
struct Dt(f32);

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
    system.run(&mut world);
    let before = engine_platform::alloc::thread_allocations().unwrap();
    for _ in 0..10 {
        system.run(&mut world);
    }
    let after = engine_platform::alloc::thread_allocations().unwrap();
    assert_eq!(
        after - before,
        0,
        "워밍업 뒤 시스템 실행 10회에서 힙 할당이 일어났습니다"
    );
}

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
