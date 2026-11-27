//! 잡 시스템의 워커 풀 (M12). 다른 크레이트는 `rayon`을 직접 쓰지 않고 이것을 거친다.
//!
//! UE 대응: `TaskGraph`의 워커 스레드 + `ParallelFor`. 워커는 상주하고(`worker-0`, `worker-1`, ..),
//! 일을 나눌 때마다 스레드를 새로 만들지 않는다 (만들면 매번 수십 µs).
//!
//! 스레드 수가 1이면(`--threads 1`, 또는 코어가 하나뿐인 플랫폼·웹) 모든 함수가 부른 스레드에서 차례로
//! 실행한다 — 풀을 만들지도 않는다.

use std::num::NonZeroUsize;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

/// 0 = 아직 정하지 않음 (코어 수).
static THREADS: AtomicUsize = AtomicUsize::new(0);
static POOL: OnceLock<usize> = OnceLock::new();

/// 이 컴퓨터의 논리 코어 수 (모르면 1).
#[must_use]
pub fn available() -> usize {
    std::thread::available_parallelism().map_or(1, NonZeroUsize::get)
}

/// 병렬 실행에 쓸 스레드 수를 정한다. `0`이면 코어 수. 정해진 값을 돌려준다.
///
/// 워커 풀은 처음 병렬 실행할 때 한 번 만들어지고 크기가 고정된다. 이후 이 값을 1로 바꾸면 순차 실행으로 돌아간다.
pub fn set_threads(threads: usize) -> usize {
    let threads = if threads == 0 { available() } else { threads };
    THREADS.store(threads, Ordering::Relaxed);
    threads
}

/// 병렬 실행에 쓸 스레드 수 (1이면 순차).
#[must_use]
pub fn threads() -> usize {
    match THREADS.load(Ordering::Relaxed) {
        0 => available(),
        n => n,
    }
}

/// 병렬로 나눠 실행하는지 (`threads() > 1`).
#[must_use]
pub fn parallel() -> bool {
    threads() > 1
}

/// 워커 풀의 크기 (아직 만들지 않았으면 `None`).
#[must_use]
pub fn pool_size() -> Option<usize> {
    POOL.get().copied()
}

fn ensure_pool() {
    POOL.get_or_init(|| {
        let size = threads().max(2);
        let built = rayon::ThreadPoolBuilder::new()
            .num_threads(size)
            .thread_name(|i| format!("worker-{i}"))
            .build_global();
        // 이미 누가 전역 풀을 만들었으면 (테스트 하네스 등) 그 풀을 그대로 쓴다.
        if built.is_err() {
            return rayon::current_num_threads();
        }
        size
    });
}

/// 지금 스레드가 워커면 그 번호 (`worker-N`의 N). 메인 스레드 등은 `None`.
#[must_use]
pub fn worker_index() -> Option<usize> {
    rayon::current_thread_index()
}

/// 두 일을 (가능하면) 동시에 실행하고 둘 다 끝나면 돌아온다.
pub fn join<A, B, RA, RB>(a: A, b: B) -> (RA, RB)
where
    A: FnOnce() -> RA + Send,
    B: FnOnce() -> RB + Send,
    RA: Send,
    RB: Send,
{
    if parallel() {
        ensure_pool();
        rayon::join(a, b)
    } else {
        (a(), b())
    }
}

/// 항목마다 `f`를 (가능하면) 여러 워커에서 나눠 실행한다. 항목끼리는 서로 다른 값이라 안전하다.
/// 모두 끝나야 돌아온다. 스레드가 1이면 차례로.
pub fn for_each<T: Send>(items: &mut [T], f: &(impl Fn(&mut T) + Sync)) {
    if items.len() <= 1 || !parallel() {
        items.iter_mut().for_each(f);
        return;
    }
    ensure_pool();
    split(items, f);
}

/// [`for_each`]와 같지만 [`threads`] 설정과 상관없이 워커 풀에서 나눠 실행한다 (항목이 하나면 지금 스레드).
/// 병렬로 돌릴지는 부르는 쪽이 이미 정했을 때 쓴다 (`App`의 스케줄: 앱마다 스레드 설정이 있다).
pub fn for_each_on_workers<T: Send>(items: &mut [T], f: &(impl Fn(&mut T) + Sync)) {
    if items.len() <= 1 {
        items.iter_mut().for_each(f);
        return;
    }
    ensure_pool();
    split(items, f);
}

fn split<T: Send>(items: &mut [T], f: &(impl Fn(&mut T) + Sync)) {
    match items {
        [] => {}
        [one] => f(one),
        _ => {
            let (left, right) = items.split_at_mut(items.len() / 2);
            rayon::join(|| split(left, f), || split(right, f));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::sync::Mutex;

    use super::{for_each, join, set_threads, worker_index};

    #[test]
    fn work_runs_on_named_workers_and_falls_back_to_one_thread() {
        set_threads(4);
        let mut items: Vec<u64> = (0..64).collect();
        let seen = Mutex::new(BTreeSet::new());
        for_each(&mut items, &|x: &mut u64| {
            *x *= 2;
            if let Ok(mut seen) = seen.lock() {
                seen.insert(std::thread::current().name().map(str::to_owned));
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        });
        assert_eq!(items[63], 126);
        let seen = seen.into_inner().unwrap_or_default();
        assert!(seen.len() > 1, "여러 워커: {seen:?}");
        assert!(
            seen.iter()
                .all(|n| n.as_deref().is_some_and(|n| n.starts_with("worker-")))
        );
        let (a, b) = join(|| 1, || 2);
        assert_eq!((a, b), (1, 2));

        set_threads(1);
        let main = std::thread::current().id();
        let mut items = [0u8; 8];
        for_each(&mut items, &|_: &mut u8| {
            assert_eq!(std::thread::current().id(), main);
        });
        assert_eq!(worker_index(), None);
        set_threads(0);
    }
}
