//! 코딩 표준 §8: 매 프레임 경로에서 힙 할당 금지 — 시스템 매개변수 실행도 예외가 아니다.
//!
//! 할당 횟수는 전역 집계라 다른 테스트와 함께 돌면 섞인다. 그래서 이 파일은 테스트 하나만 둔
//! 별도 테스트 바이너리다.

use engine_ecs::system::IntoSystem;
use engine_ecs::{Component, Query, Res, World};

struct Pos(f32);
impl Component for Pos {}
struct Vel(f32);
impl Component for Vel {}
struct Frozen;
impl Component for Frozen {}
struct Dt(f32);

fn movement(dt: Res<Dt>, mut q: Query<(&mut Pos, &Vel)>, frozen: Query<&Frozen>) {
    for (pos, vel) in &mut q {
        pos.0 += vel.0 * dt.0;
    }
    assert_eq!(frozen.count(), 34);
}

#[test]
fn param_systems_do_not_allocate_after_warmup() {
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
    let before = engine_platform::alloc::stats().unwrap();
    for _ in 0..10 {
        (system.run)(&mut world);
    }
    let after = engine_platform::alloc::stats().unwrap();
    assert_eq!(
        after.allocations - before.allocations,
        0,
        "워밍업 뒤 시스템 실행 10회에서 힙 할당이 일어났습니다"
    );
}
