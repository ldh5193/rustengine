//! 병렬 배치·병렬 순회 (M12 잡 시스템).
//!
//! 스레드 수는 프로세스 전역이라 이 파일의 테스트는 하나씩 돈다.

use std::collections::BTreeSet;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use engine_ecs::system::{
    BatchRunner, BoxedSystem, IntoSystem, JobTiming, ParamSystem, SystemKind,
};
use engine_ecs::{Commands, Component, Entity, Query, Res, ResMut, With, Without, World};

static SERIAL: Mutex<()> = Mutex::new(());

#[derive(Component, Debug, Clone, Copy, PartialEq)]
struct Pos(f64);

#[derive(Component, Debug, Clone, Copy, PartialEq)]
struct Vel(f64);

#[derive(Component)]
struct Tag(u32);

#[derive(Component)]
struct Frozen;

struct Dt(f64);

#[derive(Default)]
struct Log(Vec<&'static str>);

fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// 시스템들을 한 배치로 실행한다.
fn run_batch(world: &mut World, systems: &mut [BoxedSystem]) -> Vec<JobTiming> {
    let mut refs: Vec<&mut dyn ParamSystem> = systems
        .iter_mut()
        .filter_map(|s| match &mut s.kind {
            SystemKind::Params(p) => Some(&mut **p as &mut dyn ParamSystem),
            SystemKind::Exclusive(_) => None,
        })
        .collect();
    let mut timings = vec![JobTiming::default(); refs.len()];
    BatchRunner::default().run(world, &mut refs, &mut timings);
    timings
}

static THREADS: Mutex<BTreeSet<Option<usize>>> = Mutex::new(BTreeSet::new());
static TOTAL: AtomicUsize = AtomicUsize::new(0);
static ACTIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

fn busy() {
    let now = ACTIVE.fetch_add(1, Ordering::SeqCst) + 1;
    PEAK.fetch_max(now, Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(30));
    ACTIVE.fetch_sub(1, Ordering::SeqCst);
}

fn move_pos(dt: Res<Dt>, mut q: Query<&mut Pos>) {
    busy();
    for pos in &mut q {
        pos.0 += dt.0;
    }
}

fn damp_vel(dt: Res<Dt>, mut q: Query<&mut Vel>) {
    busy();
    for vel in &mut q {
        vel.0 *= 1.0 - dt.0;
    }
}

#[test]
fn disjoint_systems_run_at_the_same_time_and_share_reads() {
    let _serial = serial();
    engine_platform::jobs::set_threads(4);
    let mut world = World::new();
    world.insert_resource(Dt(0.5));
    world.spawn((Pos(0.0), Vel(2.0)));
    let mut systems = vec![
        move_pos.into_system(&mut world),
        damp_vel.into_system(&mut world),
    ];
    PEAK.store(0, Ordering::SeqCst);
    let timings = run_batch(&mut world, &mut systems);
    assert_eq!(
        PEAK.load(Ordering::SeqCst),
        2,
        "두 시스템이 동시에 돌아야 함"
    );
    assert!(
        timings
            .iter()
            .all(|t| t.worker.is_some() && t.start.is_some())
    );
    let (pos, vel) = world.query::<(&Pos, &Vel)>().next().unwrap();
    assert_eq!((pos.0, vel.0), (0.5, 1.0));
    // 리소스는 배치가 끝나면 월드로 돌아온다.
    assert_eq!(world.resource::<Dt>().map(|d| d.0), Some(0.5));
    engine_platform::jobs::set_threads(0);
}

fn spawn_a(commands: &mut Commands, mut log: ResMut<Log>) {
    log.0.push("a");
    commands.spawn((Tag(1),));
}

fn spawn_b(commands: &mut Commands, q: Query<&Pos>) {
    let _ = q.count();
    commands.spawn((Tag(2),));
}

#[test]
fn deferred_commands_apply_in_registration_order() {
    let _serial = serial();
    engine_platform::jobs::set_threads(4);
    let mut world = World::new();
    world.insert_resource(Log::default());
    let mut systems = vec![
        spawn_a.into_system(&mut world),
        spawn_b.into_system(&mut world),
    ];
    for _ in 0..20 {
        run_batch(&mut world, &mut systems);
    }
    let tags: Vec<(Entity, u32)> = world
        .query::<(Entity, &Tag)>()
        .map(|(e, t)| (e, t.0))
        .collect();
    let mut sorted = tags.clone();
    sorted.sort_by_key(|(e, _)| e.index());
    let order: Vec<u32> = sorted.iter().map(|(_, t)| *t).collect();
    assert_eq!(order, [1, 2].repeat(20), "적용 순서 = 등록 순서");
    assert_eq!(world.resource::<Log>().map(|l| l.0.len()), Some(20));
    engine_platform::jobs::set_threads(0);
}

struct Missing;

fn needs_missing(_m: Res<Missing>, mut q: Query<&mut Pos>) {
    for pos in &mut q {
        pos.0 = -1.0;
    }
}

#[test]
fn missing_resource_skips_only_that_system() {
    let _serial = serial();
    engine_platform::jobs::set_threads(4);
    let mut world = World::new();
    world.insert_resource(Dt(1.0));
    world.spawn((Pos(0.0), Vel(1.0)));
    let mut systems = vec![
        needs_missing.into_system(&mut world),
        damp_vel.into_system(&mut world),
    ];
    let timings = run_batch(&mut world, &mut systems);
    assert!(timings[0].start.is_none() && timings[1].start.is_some());
    let (pos, vel) = world.query::<(&Pos, &Vel)>().next().unwrap();
    assert_eq!((pos.0, vel.0), (0.0, 0.0));
    engine_platform::jobs::set_threads(0);
}

#[test]
fn overlap_follows_the_same_rules_as_inside_a_system() {
    let _serial = serial();
    let mut world = World::new();
    let access = |s: &BoxedSystem| s.access().unwrap().clone();
    let writes_pos = (|_q: Query<&mut Pos>| {}).into_system(&mut world);
    let reads_pos = (|_q: Query<&Pos>| {}).into_system(&mut world);
    let reads_pos_too = (|_q: Query<(&Pos, &Vel)>| {}).into_system(&mut world);
    let frozen_pos = (|_q: Query<&mut Pos, With<Frozen>>| {}).into_system(&mut world);
    let moving_pos = (|_q: Query<&mut Pos, Without<Frozen>>| {}).into_system(&mut world);
    let dt_mut = (|_d: ResMut<Dt>| {}).into_system(&mut world);
    let dt = (|_d: Res<Dt>| {}).into_system(&mut world);

    let why = access(&writes_pos).overlap(&access(&reads_pos)).unwrap();
    assert!(why.contains("Pos") && why.contains("쓰고"), "{why}");
    assert!(
        access(&reads_pos)
            .overlap(&access(&reads_pos_too))
            .is_none(),
        "읽기끼리는 함께"
    );
    assert!(
        access(&frozen_pos).overlap(&access(&moving_pos)).is_none(),
        "배타적 조건"
    );
    assert!(
        access(&dt_mut)
            .overlap(&access(&dt))
            .unwrap()
            .contains("Dt")
    );
    assert!(access(&dt).overlap(&access(&dt)).is_none());
}

fn heavy(x: f64) -> f64 {
    (0..20).fold(x, |acc, i| (acc * 1.000_1 + f64::from(i)).sin() * 3.0)
}

#[test]
fn par_for_each_mut_matches_sequential_and_uses_workers() {
    let _serial = serial();
    let build = || {
        let mut world = World::new();
        for i in 0..20_000 {
            if i % 3 == 0 {
                world.spawn((Pos(f64::from(i)), Vel(1.0), Frozen));
            } else {
                world.spawn((Pos(f64::from(i)), Vel(2.0)));
            }
        }
        world
    };
    let system = |mut q: Query<(&mut Pos, &Vel)>| {
        q.par_for_each_mut(|(pos, vel)| {
            pos.0 = heavy(pos.0) * vel.0;
            if let Ok(mut seen) = THREADS.lock() {
                seen.insert(engine_platform::jobs::worker_index());
            }
        });
    };
    let read =
        |world: &mut World| -> Vec<u64> { world.query::<&Pos>().map(|p| p.0.to_bits()).collect() };

    engine_platform::jobs::set_threads(1);
    let mut one = build();
    system.into_system(&mut one).run(&mut one);
    assert_eq!(THREADS.lock().unwrap().len(), 1, "한 스레드");

    engine_platform::jobs::set_threads(4);
    THREADS.lock().unwrap().clear();
    let mut many = build();
    system.into_system(&mut many).run(&mut many);
    assert!(
        THREADS.lock().unwrap().len() > 1,
        "여러 워커: {:?}",
        THREADS.lock().unwrap()
    );
    assert_eq!(read(&mut one), read(&mut many), "비트 단위로 같아야 함");

    // 읽기 전용판
    let reader = |q: Query<&Vel>| {
        q.par_for_each(|vel| {
            TOTAL.fetch_add(if vel.0 > 1.5 { 2 } else { 1 }, Ordering::Relaxed);
        });
    };
    reader.into_system(&mut many).run(&mut many);
    assert_eq!(TOTAL.load(Ordering::Relaxed), 6667 + 13333 * 2);
    engine_platform::jobs::set_threads(0);
}
