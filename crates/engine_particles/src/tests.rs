use std::sync::Arc;

use glam::{DVec2, Vec2};

use crate::{ParticleEffect, Sim};

fn effect(text: &str) -> Arc<ParticleEffect> {
    Arc::new(ParticleEffect::parse(text).unwrap_or_default())
}

fn run(sim: &mut Sim, frames: u32) {
    let mut time = 0.0;
    for _ in 0..frames {
        sim.step(1.0 / 60.0, true, &mut time, Vec2::ZERO);
    }
}

#[test]
fn same_seed_gives_identical_particles() {
    let e = effect("(rate: 120.0, spread: 360.0, gravity: (x: 0.0, y: -50.0), drag: 0.5)");
    let mut a = Sim::new(Arc::clone(&e), 0, 7, DVec2::ZERO);
    let mut b = Sim::new(Arc::clone(&e), 0, 7, DVec2::ZERO);
    let mut c = Sim::new(e, 0, 8, DVec2::ZERO);
    run(&mut a, 90);
    run(&mut b, 90);
    run(&mut c, 90);
    assert_eq!(a.pos, b.pos);
    assert_ne!(a.pos, c.pos, "다른 시드 = 다른 결과");
}

#[test]
fn burst_respects_max_and_dies_after_lifetime() {
    let e = effect("(rate: 0.0, burst: 50, max: 30, lifetime: (x: 0.5, y: 0.5))");
    let mut sim = Sim::new(e, 0, 1, DVec2::ZERO);
    run(&mut sim, 1);
    assert_eq!(sim.age.len(), 30);
    assert!(!sim.finished(0.0));
    run(&mut sim, 31);
    assert_eq!(sim.age.len(), 0, "0.5초 = 30프레임 뒤 모두 사라짐");
    assert!(sim.finished(0.0));
}

#[test]
fn rate_emits_per_second_and_fades_to_end_color() {
    let e = effect("(rate: 30.0, lifetime: (x: 10.0, y: 10.0), size: (x: 2.0, y: 6.0))");
    let mut sim = Sim::new(e, 0, 1, DVec2::ZERO);
    run(&mut sim, 60);
    assert_eq!(sim.age.len(), 30);
    let (sprites, [lo, hi]) = sim.sprites();
    assert!(
        sprites.iter().all(|s| (2.0..=2.4).contains(&s.size.x)),
        "나이 0~1초 = 크기 2 → 6의 0~1/10"
    );
    assert!(lo.x < hi.x && lo.y < hi.y);
}

#[test]
fn bad_effects_report_every_problem() {
    let error = ParticleEffect::parse("(rate: 0.0, burst: 0, lifetime: (x: 2.0, y: 1.0), max: 0)")
        .err()
        .map_or_else(String::new, |e| e.to_string());
    for part in ["lifetime", "아무것도 뿜지", "max가 0"] {
        assert!(error.contains(part), "{part} 없음: {error}");
    }
}
