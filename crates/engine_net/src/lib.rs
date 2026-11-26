//! 멀티플레이 (M8, 계획 `docs/plans/multiplayer.md`).
//!
//! 서버 권한 + 클라이언트 예측. 신뢰성 계층(ack·재전송·조각화)은 `renet` 코어, 나머지는 직접 구현한다.
//!
//! - N0 전송과 직렬화: [`codec`], [`LinkConditioner`], [`MemoryNetwork`] → [`ServerEndpoint`]·[`ClientEndpoint`]
//! - N1 복제: [`NetPlugin`] + [`NetServer`] 또는 [`NetClient`] 리소스, `app.replicate::<T>()`
//!
//! ```ignore
//! // 서버                                              // 클라이언트
//! app.add_plugins(NetPlugin)                           app.add_plugins(NetPlugin)
//!    .insert_resource(NetServer::new(endpoint))           .insert_resource(NetClient::new(endpoint));
//!    .replicate::<Enemy>();   // Enemy가 있는 엔티티를 복제 (UE: bReplicates)
//! ```

mod channels;
mod client;
pub mod codec;
mod commands;
mod conditioner;
mod predict;
pub mod protocol;
mod server;
mod transport;
mod udp;

use std::collections::BTreeSet;
use std::time::Duration;

use engine_app::{App, AppArgs, AppExit, FrameClock, Plugin, Stage, request_exit};
use engine_command::CommandAppExt;
use engine_ecs::{Component, Entity, With, Without, World};
use engine_reflect::Reflect;
use engine_scene::SceneAppExt;

pub use channels::{CHANNEL_MEMORY, ClientChannel, RESEND, ServerChannel, connection_config};
pub use client::{ClientStats, INPUT_REDUNDANCY, NetClient};
pub use commands::{NetConditioner, NetEntities, NetLink, NetStats};
pub use conditioner::{Link, LinkConditioner};
pub use predict::PredictionAppExt;
pub use renet;
pub use server::{NetServer, ServerStats};
pub use transport::{
    ClientEndpoint, LinkStats, MemoryNetwork, MemorySocket, PeerId, ServerEndpoint, Socket,
};
pub use udp::{MAX_CLIENTS, SERVER_PEER, UdpClientSocket, UdpError, UdpServerSocket, protocol_id};

/// 네트워크 엔티티 ID. 서버가 1부터 발급하고 재사용하지 않는다 (UE: `NetGUID`).
/// 서버·클라이언트 양쪽 엔티티에 붙는다 (등록 컴포넌트가 아니라 복제·씬 저장 대상은 아니다).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NetId(pub u32);

impl std::fmt::Display for NetId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "n{}", self.0)
    }
}

/// 복제 대상 표시 (서버). 클라이언트에서는 "서버가 만든 엔티티" 표시.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Replicated;

/// 이 클라이언트가 직접 계산하는 엔티티 (클라이언트 예측, N3). 보간하지 않는다.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Predicted;

/// 엔티티를 조종하는 클라이언트 (서버가 붙이고 복제된다). 클라이언트는 `NetClient::client_id()`와 비교해 내 것을 안다.
/// UE: `PlayerController`가 빙의(possess)한 Pawn의 Owner.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Owner {
    /// 서버가 부르는 클라이언트 번호
    pub client: u64,
}

/// 복제 규칙: 등록된 컴포넌트 중 보내지 않을 것 (기본: 서버에서만 도는 `Script`).
#[derive(Debug, Clone)]
pub struct ReplicationRules {
    /// 보내지 않을 컴포넌트 이름
    pub excluded: BTreeSet<&'static str>,
}

impl Default for ReplicationRules {
    fn default() -> Self {
        Self {
            excluded: BTreeSet::from(["Script"]),
        }
    }
}

/// 복제 설정 확장.
pub trait ReplicationAppExt {
    /// `T`를 가진 엔티티를 복제한다 (서버에서 `Replicated`를 붙인다).
    fn replicate<T: Component>(&mut self) -> &mut Self;
    /// 이 컴포넌트는 보내지 않는다 (서버 전용 상태).
    fn replicate_exclude(&mut self, component: &'static str) -> &mut Self;
}

impl ReplicationAppExt for App {
    fn replicate<T: Component>(&mut self) -> &mut Self {
        self.add_systems(Stage::PostUpdate, |world: &mut World| {
            if !world.contains_resource::<NetServer>() {
                return;
            }
            let fresh: Vec<Entity> = world
                .query_filtered::<Entity, (With<T>, Without<Replicated>)>()
                .collect();
            for entity in fresh {
                world.insert(entity, Replicated);
            }
        })
    }

    fn replicate_exclude(&mut self, component: &'static str) -> &mut Self {
        if let Some(rules) = self.world_mut().resource_mut::<ReplicationRules>() {
            rules.excluded.insert(component);
        } else {
            let mut rules = ReplicationRules::default();
            rules.excluded.insert(component);
            self.insert_resource(rules);
        }
        self
    }
}

/// 멀티플레이 플러그인. 역할은 리소스로 정한다: [`NetServer`]가 있으면 서버, [`NetClient`]가 있으면 클라이언트, 둘 다 없으면 아무것도 안 함.
#[derive(Debug, Default)]
pub struct NetPlugin;

impl Plugin for NetPlugin {
    fn build(&self, app: &mut App) {
        if !app.world().contains_resource::<ReplicationRules>() {
            app.insert_resource(ReplicationRules::default());
        }
        app.register_component::<Owner>()
            .add_systems(Stage::First, server::server_receive)
            .add_systems(Stage::First, client::client_receive)
            .add_systems(Stage::Last, server::server_send)
            .add_systems(Stage::Last, client::client_send)
            .register_command::<NetStats>()
            .register_command::<NetEntities>()
            .register_command::<NetConditioner>();
        start_from_args(app);
    }
}

/// `--serve PORT` / `--connect ADDR`: UDP 서버·클라이언트 리소스를 만든다. 실패하면 로그를 남기고 종료 코드 4로 끝낸다.
fn start_from_args(app: &mut App) {
    let Some(args) = app.world().resource::<AppArgs>().cloned() else {
        return;
    };
    let protocol = protocol_id(PROTOCOL);
    if args.headless && (args.serve.is_some() || args.connect.is_some()) {
        // 헤드리스는 기본적으로 최대 속도로 돈다. 상대가 실시간으로 도는 네트워크에서는 실시간으로
        app.set_headless_pacing(Some(Duration::from_nanos(
            engine_time::Time::DEFAULT_FIXED_STEP_NANOS,
        )));
    }
    if let Some(port) = args.serve {
        let addr = std::net::SocketAddr::from(([0, 0, 0, 0], port));
        match UdpServerSocket::bind(addr, protocol) {
            Ok(socket) => {
                let local = Socket::local_addr(&socket);
                tracing::info!(addr = ?local, "멀티플레이 서버 (UDP)");
                app.insert_resource(NetServer::new(ServerEndpoint::new(socket)));
            }
            Err(error) => {
                tracing::error!(%error, "멀티플레이 서버를 열 수 없습니다");
                request_exit(app.world_mut(), AppExit::Error(4));
            }
        }
    }
    if let Some(text) = &args.connect {
        let addr = text
            .parse::<std::net::SocketAddr>()
            .map_err(|e| e.to_string())
            .and_then(|addr| {
                UdpClientSocket::connect(addr, protocol, args.seed).map_err(|e| e.to_string())
            });
        match addr {
            Ok(socket) => {
                tracing::info!(server = %text, client_id = socket.client_id(), "멀티플레이 클라이언트 (UDP)");
                app.insert_resource(NetClient::new(ClientEndpoint::connect(socket, SERVER_PEER)));
            }
            Err(error) => {
                tracing::error!(%error, server = %text, "서버에 붙을 수 없습니다 (주소 형식: 127.0.0.1:5000)");
                request_exit(app.world_mut(), AppExit::Error(4));
            }
        }
    }
}

/// netcode 프로토콜 이름 (엔진 버전과 함께 해시). 게임 구분은 연결 뒤 사전 해시가 맡는다.
const PROTOCOL: &str = "rustengine";

/// 복제 상태 요약: `NetId` 순으로 (ID, 이름, [(컴포넌트, 인코딩된 바이트)]). 제외 규칙을 따른다.
pub type ReplicatedState = Vec<(NetId, Option<String>, Vec<(&'static str, Vec<u8>)>)>;

/// 이 월드의 복제 엔티티 상태 (서버·클라이언트 공통). 서버와 클라이언트의 값을 바이트 단위로 비교할 때 쓴다.
#[must_use]
pub fn replicated_state(world: &mut World) -> ReplicatedState {
    let Some(registry) = world.remove_resource::<engine_scene::TypeRegistry>() else {
        return Vec::new();
    };
    let rules = world
        .resource::<ReplicationRules>()
        .cloned()
        .unwrap_or_default();
    let dict = server::dictionary(&registry);
    let mut pairs: Vec<(Entity, NetId)> = world
        .query::<(Entity, &NetId)>()
        .map(|(e, id)| (e, *id))
        .collect();
    pairs.sort_by_key(|(_, id)| *id);
    let out = pairs
        .into_iter()
        .map(|(entity, id)| {
            let name = world
                .get::<engine_ecs::Name>(entity)
                .map(|n| n.as_str().to_owned());
            let components = registry
                .iter()
                .filter(|r| !rules.excluded.contains(r.name()))
                .filter_map(|r| {
                    r.value_of(world, entity)
                        .map(|v| (r.name(), protocol::value_bytes(&v, &dict)))
                })
                .collect();
            (id, name, components)
        })
        .collect();
    world.insert_resource(registry);
    out
}

/// 이번 프레임의 실제 경과 시간 (일시정지·배속과 무관 — 네트워크는 멈추지 않는다).
fn frame_delta(world: &World) -> Duration {
    world
        .resource::<FrameClock>()
        .map_or(Duration::ZERO, |c| c.real_delta)
}

#[cfg(test)]
mod prediction_tests;
#[cfg(test)]
mod replication_tests;
#[cfg(test)]
mod tests;
