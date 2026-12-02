//! 명령 큐: 어디서 온 명령이든 프레임 맨 앞(`Stage::Commands`)에서 순서대로 실행한다.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use engine_ecs::World;
use engine_time::Time;
use serde_json::Value as Json;

use crate::journal::{Journal, Replay};
use crate::{Access, CommandError, CommandRegistry};

/// 명령을 보낸 쪽.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// 원격 제어 (JSON-RPC, MCP).
    Remote,
    /// 저널 재생.
    Replay,
    /// 같은 프로세스 안 (콘솔, 테스트).
    Local,
}

impl Source {
    /// `remote` / `replay` / `local`.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Remote => "remote",
            Self::Replay => "replay",
            Self::Local => "local",
        }
    }
}

/// 명령 실행 결과와 실행된 프레임.
#[derive(Debug, Clone)]
pub struct CommandResponse {
    /// 명령이 실행된 프레임 번호.
    pub frame: u64,
    /// 결과.
    pub result: Result<Json, CommandError>,
}

/// 결과를 돌려받을 콜백. 원격 서버는 여기서 소켓으로 응답을 보낸다.
pub type Reply = Box<dyn FnOnce(CommandResponse) + Send>;

/// 실행 대기 중인 명령.
pub struct CommandRequest {
    /// 명령 이름 (`time.step`).
    pub method: String,
    /// 인자 (JSON 객체 또는 `null`).
    pub params: Json,
    /// 보낸 쪽.
    pub source: Source,
    /// 결과 콜백. 없으면 결과를 버린다.
    pub reply: Option<Reply>,
}

#[derive(Default)]
struct Inbox {
    requests: Mutex<VecDeque<CommandRequest>>,
    pending: AtomicUsize,
}

/// 다른 스레드에서 명령을 넣는 손잡이. 복제해서 여러 연결이 나눠 쓴다.
#[derive(Clone, Default)]
pub struct CommandSender(Arc<Inbox>);

impl CommandSender {
    /// 명령을 큐 끝에 넣는다. 다음 프레임 맨 앞에서 실행된다.
    pub fn send(&self, request: CommandRequest) {
        self.0
            .requests
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push_back(request);
        self.0.pending.fetch_add(1, Ordering::Release);
    }

    fn has_pending(&self) -> bool {
        self.0.pending.load(Ordering::Acquire) > 0
    }

    fn pop(&self) -> Option<CommandRequest> {
        let request = self
            .0
            .requests
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop_front();
        if request.is_some() {
            self.0.pending.fetch_sub(1, Ordering::AcqRel);
        }
        request
    }
}

/// 명령 큐 리소스.
#[derive(Default)]
pub struct CommandQueue {
    inbox: CommandSender,
}

impl CommandQueue {
    /// 다른 스레드·시스템이 쓸 손잡이.
    #[must_use]
    pub fn sender(&self) -> CommandSender {
        self.inbox.clone()
    }
}

/// 이 프레임 번호까지는 다음 명령을 실행하지 않는다 (`time.step`, `profile.capture`가 건다).
#[derive(Debug, Clone, Copy)]
pub struct CommandBarrier {
    /// 마지막으로 기다릴 프레임.
    pub until_frame: u64,
}

pub(crate) fn process_commands(world: &mut World) {
    let frame = world.resource::<Time>().map_or(0, Time::frame);
    let waiting = world
        .resource::<CommandBarrier>()
        .is_some_and(|b| frame <= b.until_frame);
    let due = world.resource::<Replay>().is_some_and(|r| r.is_due(frame))
        || world
            .resource::<CommandQueue>()
            .is_some_and(|q| q.inbox.has_pending());
    if waiting || !due {
        return;
    }
    let Some(registry) = world.remove_resource::<CommandRegistry>() else {
        return;
    };
    loop {
        let frame = world.resource::<Time>().map_or(0, Time::frame);
        if let Some(barrier) = world.resource::<CommandBarrier>() {
            if frame <= barrier.until_frame {
                break;
            }
            world.remove_resource::<CommandBarrier>();
        }
        let next = world
            .resource_mut::<Replay>()
            .and_then(|replay| replay.pop_due(frame))
            .or_else(|| world.resource::<CommandQueue>().and_then(|q| q.inbox.pop()));
        let Some(request) = next else {
            break;
        };
        run_one(world, &registry, request, frame);
    }
    world.insert_resource(registry);
}

fn run_one(world: &mut World, registry: &CommandRegistry, request: CommandRequest, frame: u64) {
    let CommandRequest {
        method,
        params,
        source,
        reply,
    } = request;
    if source == Source::Replay
        && method == <crate::builtin::EngineExit as crate::Command>::NAME
        && remote_active(world)
    {
        // 원격 제어 중 재생은 끝에서 멈춰 조사하므로 녹화된 종료를 따르지 않는다
        tracing::info!(target: "command", frame, "재생: 녹화된 engine.exit 건너뜀 (원격 제어 중 — 재생 끝에서 일시정지)");
        return;
    }
    let access = registry.get(&method).map(crate::CommandEntry::access);
    let result = registry.execute(world, source, &method, &params);
    match (&result, access) {
        (Ok(_), Some(Access::Read)) => {
            tracing::debug!(target: "command", method, source = source.as_str(), "명령 실행");
        }
        (Ok(_), Some(access)) => {
            tracing::info!(
                target: "command",
                method,
                params = %params,
                source = source.as_str(),
                access = access.as_str(),
                "명령 실행"
            );
            if let Some(journal) = world.resource_mut::<Journal>() {
                journal.record(frame, &method, &params);
            }
        }
        (Err(error), _) => tracing::warn!(
            target: "command",
            method,
            code = error.code,
            source = source.as_str(),
            "명령 실패: {}",
            error.message
        ),
        (Ok(_), None) => {}
    }
    if let Some(reply) = reply {
        reply(CommandResponse { frame, result });
    }
}

fn remote_active(world: &World) -> bool {
    world
        .resource::<engine_app::AppArgs>()
        .is_some_and(|a| a.remote.is_some())
}
