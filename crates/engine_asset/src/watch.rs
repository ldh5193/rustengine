//! 파일 감시 (핫 리로드): 백그라운드 스레드가 불러온 파일의 크기·수정 시각을 주기적으로 비교한다.
//!
//! OS 알림(`notify` 크레이트) 대신 폴링을 쓴다: 모든 플랫폼에서 같게 동작하고 의존성이 없으며,
//! 개발 중 감시하는 파일은 많아야 수백 개라 0.3초 간격이면 충분히 싸다.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use crate::AssetId;

const INTERVAL: Duration = Duration::from_millis(300);

type Stamp = Option<(u64, SystemTime)>;

#[derive(Default)]
struct Shared {
    watched: Vec<(AssetId, PathBuf, Stamp)>,
    changed: Vec<AssetId>,
    /// 감시하던 파일이 사라짐 (이름이 바뀌었을 수 있음) → 색인을 다시 만들어야 한다.
    missing: bool,
}

/// 감시기 손잡이. 스레드는 프로세스가 끝날 때 함께 끝난다.
#[derive(Clone)]
pub(crate) struct Watcher(Arc<Mutex<Shared>>);

impl Watcher {
    pub(crate) fn start() -> Option<Self> {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let thread_shared = Arc::clone(&shared);
        let started = engine_platform::thread::spawn_named("asset-watch", move || {
            loop {
                std::thread::sleep(INTERVAL);
                let mut guard = thread_shared.lock().unwrap_or_else(PoisonError::into_inner);
                let Shared {
                    watched,
                    changed,
                    missing,
                } = &mut *guard;
                for (id, path, stamp) in watched.iter_mut() {
                    let now = engine_platform::fs::stamp(path);
                    if now.is_none() && stamp.is_some() {
                        *missing = true;
                    }
                    if now != *stamp {
                        *stamp = now;
                        if now.is_some() {
                            changed.push(*id);
                        }
                    }
                }
            }
        });
        match started {
            Ok(()) => Some(Self(shared)),
            Err(error) => {
                tracing::warn!(%error, "에셋 감시 스레드를 시작할 수 없습니다 (핫 리로드 꺼짐)");
                None
            }
        }
    }

    /// 파일을 감시 목록에 넣는다 (이미 있으면 경로와 기준 시각을 갱신).
    pub(crate) fn watch(&self, id: AssetId, path: PathBuf) {
        let stamp = engine_platform::fs::stamp(&path);
        let mut guard = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(slot) = guard.watched.iter_mut().find(|(i, ..)| *i == id) {
            *slot = (id, path, stamp);
        } else {
            guard.watched.push((id, path, stamp));
        }
    }

    /// 바뀐 에셋과 "사라진 파일이 있는지"를 가져간다.
    pub(crate) fn take(&self) -> (Vec<AssetId>, bool) {
        let mut guard = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let missing = std::mem::take(&mut guard.missing);
        (std::mem::take(&mut guard.changed), missing)
    }
}
