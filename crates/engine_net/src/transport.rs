//! 전송: 바이트 패킷을 주고받는 소켓과, renet(신뢰성 계층)을 소켓에 잇는 서버·클라이언트 끝점.
//!
//! ```text
//!  게임 ── send_message(채널, 바이트) ──► RenetClient ── 패킷 ──► Socket ──(조건기)──► Socket ──► RenetServer ──► 게임
//!                                         (ack·재전송·조각화)        (메모리 / UDP)
//! ```
//! renet은 시계를 직접 보지 않는다 (`update(dt)`로 받는다) → 고정 틱으로 돌리면 결정적이다.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use renet::{ConnectionConfig, RenetClient, RenetServer};

use crate::channels::connection_config;
use crate::conditioner::{Link, LinkConditioner};

/// 끝점 주소. 메모리 전송에서는 임의 번호, UDP(N4)에서는 연결 번호.
pub type PeerId = u64;

/// 패킷 소켓 (UDP 소켓과 같은 모양: 순서·도착 보장 없음).
pub trait Socket: Send + Sync {
    /// `now` 시각에 `to`에게 패킷을 보낸다.
    fn send(&mut self, now: Duration, to: PeerId, bytes: &[u8]);
    /// `now`까지 도착한 패킷을 `out`에 넣는다.
    fn recv(&mut self, now: Duration, out: &mut Vec<(PeerId, Vec<u8>)>);
    /// (클라이언트) 전송 계층 연결이 끝났는지. 메모리 전송은 처음부터 연결.
    fn is_connected(&self) -> bool {
        true
    }
    /// (클라이언트) 전송 계층이 끊겼는지 (서버 시간 초과·거부).
    fn is_disconnected(&self) -> bool {
        false
    }
    /// (서버) 전송 계층에서 끊긴 상대 (시간 초과·연결 끊기 패킷). 꺼내면 비워진다.
    fn take_disconnects(&mut self) -> Vec<PeerId> {
        Vec::new()
    }
    /// 묶인 주소 (UDP).
    fn local_addr(&self) -> Option<std::net::SocketAddr> {
        None
    }
    /// 보내는 패킷에 링크 조건을 건다. 지원하지 않으면 `false` (메모리 전송은 [`MemoryNetwork::set_conditioner`]).
    fn set_conditioner(&mut self, _conditioner: LinkConditioner) -> bool {
        false
    }
}

#[derive(Debug)]
struct InFlight {
    arrive: Duration,
    seq: u64,
    from: PeerId,
    bytes: Vec<u8>,
}

#[derive(Debug, Default)]
struct Hub {
    inboxes: BTreeMap<PeerId, Vec<InFlight>>,
    links: BTreeMap<(PeerId, PeerId), Link>,
    conditioner: LinkConditioner,
    seed: u64,
    seq: u64,
}

impl Hub {
    fn link(&mut self, from: PeerId, to: PeerId) -> &mut Link {
        let (conditioner, seed) = (self.conditioner, self.seed);
        self.links.entry((from, to)).or_insert_with(|| {
            Link::new(
                conditioner,
                seed ^ from.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ to.rotate_left(32),
            )
        })
    }
}

/// 프로세스 안 가상 네트워크 (테스트·한 프로세스 서버+클라이언트). 복제해도 같은 네트워크를 가리킨다.
///
/// 시각은 보내는 쪽 `now` + 조건기 지연 → 받는 쪽 `now`가 그 시각을 지나면 도착한다.
/// 서버·클라이언트가 같은 고정 틱으로 돌면 결과가 결정적이다.
#[derive(Debug, Clone, Default)]
pub struct MemoryNetwork(Arc<Mutex<Hub>>);

/// 링크 통계.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LinkStats {
    /// 보낸 패킷
    pub sent: u64,
    /// 버린 패킷
    pub dropped: u64,
}

impl MemoryNetwork {
    /// 조건기 난수 시드로 만든다.
    #[must_use]
    pub fn new(seed: u64) -> Self {
        Self(Arc::new(Mutex::new(Hub {
            seed,
            ..Hub::default()
        })))
    }

    fn hub(&self) -> MutexGuard<'_, Hub> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 주소 `id`의 소켓.
    #[must_use]
    pub fn socket(&self, id: PeerId) -> MemorySocket {
        self.hub().inboxes.entry(id).or_default();
        MemorySocket {
            net: self.clone(),
            id,
        }
    }

    /// 모든 링크(이미 있는 것 + 앞으로 생길 것)의 조건을 바꾼다.
    pub fn set_conditioner(&self, conditioner: LinkConditioner) {
        let mut hub = self.hub();
        hub.conditioner = conditioner;
        for link in hub.links.values_mut() {
            link.conditioner = conditioner;
        }
    }

    /// 한 방향 링크의 조건을 바꾼다.
    pub fn set_link(&self, from: PeerId, to: PeerId, conditioner: LinkConditioner) {
        self.hub().link(from, to).conditioner = conditioner;
    }

    /// 한 방향 링크 통계.
    #[must_use]
    pub fn stats(&self, from: PeerId, to: PeerId) -> LinkStats {
        self.hub()
            .links
            .get(&(from, to))
            .map_or_else(LinkStats::default, |l| LinkStats {
                sent: l.sent,
                dropped: l.dropped,
            })
    }
}

/// [`MemoryNetwork`]의 한 끝점.
#[derive(Debug, Clone)]
pub struct MemorySocket {
    net: MemoryNetwork,
    id: PeerId,
}

impl Socket for MemorySocket {
    fn send(&mut self, now: Duration, to: PeerId, bytes: &[u8]) {
        let mut hub = self.net.hub();
        let delays = hub.link(self.id, to).schedule();
        for delay in delays {
            hub.seq += 1;
            let seq = hub.seq;
            hub.inboxes.entry(to).or_default().push(InFlight {
                arrive: now + delay,
                seq,
                from: self.id,
                bytes: bytes.to_vec(),
            });
        }
    }

    fn recv(&mut self, now: Duration, out: &mut Vec<(PeerId, Vec<u8>)>) {
        let mut hub = self.net.hub();
        let Some(inbox) = hub.inboxes.get_mut(&self.id) else {
            return;
        };
        let mut arrived: Vec<InFlight> = Vec::new();
        let mut i = 0;
        while i < inbox.len() {
            if inbox[i].arrive <= now {
                arrived.push(inbox.swap_remove(i));
            } else {
                i += 1;
            }
        }
        arrived.sort_by_key(|p| (p.arrive, p.seq));
        out.extend(arrived.into_iter().map(|p| (p.from, p.bytes)));
    }
}

/// 서버 끝점: renet 서버 + 소켓. 처음 패킷을 보낸 주소를 새 클라이언트로 받아들인다 (메모리 전송용; UDP는 N4에서 netcode 핸드셰이크).
pub struct ServerEndpoint {
    /// 신뢰성 계층 (메시지 보내기·받기는 여기로)
    pub renet: RenetServer,
    socket: Box<dyn Socket>,
    now: Duration,
    buffer: Vec<(PeerId, Vec<u8>)>,
}

impl std::fmt::Debug for ServerEndpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerEndpoint")
            .field("now", &self.now)
            .field("clients", &self.renet.clients_id())
            .finish_non_exhaustive()
    }
}

impl ServerEndpoint {
    /// 기본 채널 설정으로.
    #[must_use]
    pub fn new(socket: impl Socket + 'static) -> Self {
        Self::with_config(socket, connection_config())
    }

    /// 채널 설정을 지정해서.
    #[must_use]
    pub fn with_config(socket: impl Socket + 'static, config: ConnectionConfig) -> Self {
        Self {
            renet: RenetServer::new(config),
            socket: Box::new(socket),
            now: Duration::ZERO,
            buffer: Vec::new(),
        }
    }

    /// 묶인 주소 (UDP).
    #[must_use]
    pub fn local_addr(&self) -> Option<std::net::SocketAddr> {
        self.socket.local_addr()
    }

    /// 보내는 패킷에 링크 조건 (지원하는 소켓만).
    pub fn set_conditioner(&mut self, conditioner: LinkConditioner) -> bool {
        self.socket.set_conditioner(conditioner)
    }

    /// 지금 시각 (받은 `dt`의 합).
    #[must_use]
    pub fn now(&self) -> Duration {
        self.now
    }

    /// 틱 시작: 시간을 진행하고 도착한 패킷을 renet에 넣는다. 이 뒤에 `renet.receive_message`.
    pub fn receive(&mut self, dt: Duration) {
        self.now += dt;
        self.renet.update(dt);
        self.socket.recv(self.now, &mut self.buffer);
        for gone in self.socket.take_disconnects() {
            self.renet.remove_connection(gone);
        }
        for (from, bytes) in self.buffer.drain(..) {
            if !self.renet.is_connected(from) {
                if self.renet.disconnections_id_iter().any(|id| id == from) {
                    continue;
                }
                self.renet.add_connection(from);
            }
            if bytes.is_empty() {
                continue; // 인사 (메모리 전송의 첫 패킷, UDP 연결 완료)
            }
            if let Err(error) = self.renet.process_packet_from(&bytes, from) {
                tracing::debug!(from, %error, "패킷 처리 실패");
            }
        }
    }

    /// 틱 끝: `renet.send_message`로 쌓은 메시지를 패킷으로 만들어 보낸다.
    pub fn flush(&mut self) {
        for id in self.renet.clients_id() {
            match self.renet.get_packets_to_send(id) {
                Ok(packets) => {
                    for packet in packets {
                        self.socket.send(self.now, id, &packet);
                    }
                }
                Err(error) => tracing::debug!(id, %error, "보낼 패킷 없음"),
            }
        }
    }
}

/// 클라이언트 끝점: renet 클라이언트 + 소켓 + 서버 주소.
pub struct ClientEndpoint {
    /// 신뢰성 계층
    pub renet: RenetClient,
    socket: Box<dyn Socket>,
    server: PeerId,
    now: Duration,
    buffer: Vec<(PeerId, Vec<u8>)>,
}

impl std::fmt::Debug for ClientEndpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClientEndpoint")
            .field("server", &self.server)
            .field("now", &self.now)
            .field("connected", &self.renet.is_connected())
            .finish_non_exhaustive()
    }
}

impl ClientEndpoint {
    /// 소켓으로 서버에 붙는다 (UDP 등): 전송 계층 연결이 끝나면 renet도 연결 상태가 된다.
    #[must_use]
    pub fn connect(socket: impl Socket + 'static, server: PeerId) -> Self {
        let mut renet = RenetClient::new(connection_config());
        renet.set_connecting();
        Self {
            renet,
            socket: Box::new(socket),
            server,
            now: Duration::ZERO,
            buffer: Vec::new(),
        }
    }

    /// 보내는 패킷에 링크 조건 (지원하는 소켓만).
    pub fn set_conditioner(&mut self, conditioner: LinkConditioner) -> bool {
        self.socket.set_conditioner(conditioner)
    }

    /// 메모리 전송으로 서버에 붙는다: 인사 패킷을 보내고 바로 연결 상태가 된다.
    #[must_use]
    pub fn connect_memory(socket: MemorySocket, server: PeerId) -> Self {
        let mut socket = socket;
        socket.send(Duration::ZERO, server, &[]);
        let mut renet = RenetClient::new(connection_config());
        renet.set_connected();
        Self {
            renet,
            socket: Box::new(socket),
            server,
            now: Duration::ZERO,
            buffer: Vec::new(),
        }
    }

    /// 지금 시각.
    #[must_use]
    pub fn now(&self) -> Duration {
        self.now
    }

    /// 틱 시작: 시간 진행 + 도착한 패킷 처리. 서버가 아닌 곳에서 온 패킷은 버린다.
    pub fn receive(&mut self, dt: Duration) {
        self.now += dt;
        self.renet.update(dt);
        self.socket.recv(self.now, &mut self.buffer);
        if self.renet.is_connecting() && self.socket.is_connected() {
            self.renet.set_connected();
        }
        if self.socket.is_disconnected() && !self.renet.is_disconnected() {
            self.renet.disconnect_due_to_transport();
        }
        for (from, bytes) in self.buffer.drain(..) {
            if from == self.server && !bytes.is_empty() {
                self.renet.process_packet(&bytes);
            }
        }
    }

    /// 틱 끝: 쌓은 메시지를 보낸다.
    pub fn flush(&mut self) {
        for packet in self.renet.get_packets_to_send() {
            self.socket.send(self.now, self.server, &packet);
        }
    }
}
