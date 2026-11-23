//! ECS 성능 측정: 같은 작업을 평범한 `Vec` 순회와 비교한다.
//!
//! ```text
//! cargo run --release -p ecs_bench
//! ```

use std::hint::black_box;
use std::time::Instant;

use engine::diag::{LogConfig, init_logging};
use engine::prelude::*;

#[derive(Clone, Copy)]
struct Pos([f32; 3]);
impl Component for Pos {}

#[derive(Clone, Copy)]
struct Vel([f32; 3]);
impl Component for Vel {}

struct Tag;
impl Component for Tag {}

const N: usize = 100_000;
const ROUNDS: u32 = 200;

fn best_of<F: FnMut()>(mut f: F) -> f64 {
    let mut best = f64::MAX;
    for _ in 0..5 {
        let start = Instant::now();
        f();
        best = best.min(start.elapsed().as_secs_f64());
    }
    best
}

#[expect(clippy::cast_precision_loss, reason = "측정값 보고용")]
fn ns_per_entity(secs: f64, count: usize) -> f64 {
    secs * 1e9 / count as f64
}

fn main() {
    let _ = init_logging(&LogConfig::default());
    let dt = black_box(0.016_f32);

    // 1) 기준선: Vec<(Pos, Vel)> 순회
    let mut plain: Vec<(Pos, Vel)> = (0..N).map(|_| (Pos([0.0; 3]), Vel([1.0; 3]))).collect();
    let plain_secs = best_of(|| {
        for _ in 0..ROUNDS {
            for (p, v) in &mut plain {
                for i in 0..3 {
                    p.0[i] += v.0[i] * dt;
                }
            }
        }
        black_box(&plain);
    });

    // 2) ECS 쿼리 순회 (아키타입 2개로 나눠 둠: 절반은 Tag가 붙어 있음)
    let mut world = World::new();
    let spawn_secs = best_of(|| {
        let mut w = World::new();
        for i in 0..N {
            if i % 2 == 0 {
                w.spawn((Pos([0.0; 3]), Vel([1.0; 3])));
            } else {
                w.spawn((Pos([0.0; 3]), Vel([1.0; 3]), Tag));
            }
        }
        black_box(&w);
        world = w;
    });
    let query_secs = best_of(|| {
        for _ in 0..ROUNDS {
            for (p, v) in world.query::<(&mut Pos, &Vel)>() {
                for i in 0..3 {
                    p.0[i] += v.0[i] * dt;
                }
            }
        }
    });

    // 3) 구조 변경: 컴포넌트 추가·제거 (아키타입 이동)
    let entities: Vec<Entity> = world.query::<Entity>().collect();
    let churn_secs = best_of(|| {
        for &e in &entities {
            world.insert(e, Tag);
        }
        for &e in &entities {
            world.remove::<Tag>(e);
        }
    });

    let iterations = N * ROUNDS as usize;
    info!(entities = N, rounds = ROUNDS, "ECS 측정 (5회 중 최소)");
    info!(
        ns_per_entity = format!("{:.2}", ns_per_entity(plain_secs, iterations)),
        "기준선: Vec<(Pos, Vel)> 순회"
    );
    info!(
        ns_per_entity = format!("{:.2}", ns_per_entity(query_secs, iterations)),
        ratio = format!("{:.2}x", query_secs / plain_secs),
        "ECS 쿼리 (&mut Pos, &Vel)"
    );
    info!(
        ns_per_entity = format!("{:.1}", ns_per_entity(spawn_secs, N)),
        "스폰"
    );
    info!(
        ns_per_op = format!("{:.1}", ns_per_entity(churn_secs, entities.len() * 2)),
        "컴포넌트 추가/제거 (아키타입 이동)"
    );
}
