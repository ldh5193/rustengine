//! 실제 네트워크: UDP + netcode 1.02 연결 (`renetcode`, M8 N4).
//!
//! ```text
//! renet 패킷 ──► NetcodeClient (연결 요청·도전·응답, 시간 초과, 패킷 암호화) ──► UDP ──► NetcodeServer ──► renet
//! ```
//! 지금은 **비보안(Unsecure) 연결**: 아무 클라이언트나 붙는다 (개발·LAN용). 공개 서버에는 연결 토큰을 발급하는
//! 인증 서버가 필요하다 (`ServerAuthentication::Secure`, 나중).
//!
//! 보내는 패킷에 링크 조건기를 걸 수 있다 (`net.conditioner`) → 실제 UDP에서도 지연·손실 실험.

use std::net::SocketAddr;
use std::time::Duration;

use engine_app::Rng;
use engine_platform::net::{MAX_DATAGRAM, Udp};
use renetcode::{
    ClientAuthentication, NetcodeClient, NetcodeServer, ServerAuthentication, ServerConfig,
    ServerResult,
};

use crate::conditioner::{Link, LinkConditioner};
use crate::transport::{PeerId, Socket};

/// 서버 주소 (클라이언트 쪽에서 서버를 부르는 번호).
pub const SERVER_PEER: PeerId = 0;

/// 동시에 붙을 수 있는 클라이언트 수.
pub const MAX_CLIENTS: usize = 16;

/// UDP 연결 실패.
#[derive(Debug, thiserror::Error)]
pub enum UdpError {
    /// 소켓을 묶지 못함
    #[error("UDP 소켓 {addr}: {source}")]
    Bind {
        /// 주소
        addr: SocketAddr,
        /// OS 에러
        source: std::io::Error,
    },
    /// netcode 설정 실패
    #[error("netcode: {0}")]
    Netcode(String),
}

/// 보내는 패킷 대기열 (조건기 지연).
#[derive(Debug)]
struct Outbox {
    link: Link,
    queue: Vec<(Duration, SocketAddr, Vec<u8>)>,
}

impl Outbox {
    fn new(seed: u64) -> Self {
        Self {
            link: Link::new(LinkConditioner::default(), seed),
            queue: Vec::new(),
        }
    }

    fn push(&mut self, udp: &Udp, now: Duration, to: SocketAddr, bytes: &[u8]) {
        if self.link.conditioner.is_perfect() {
            send(udp, to, bytes);
            return;
        }
        for delay in self.link.schedule() {
            self.queue.push((now + delay, to, bytes.to_vec()));
        }
    }

    fn flush(&mut self, udp: &Udp, now: Duration) {
        if self.queue.is_empty() {
            return;
        }
        self.queue.sort_by_key(|(due, _, _)| *due);
        let ready = self.queue.partition_point(|(due, _, _)| *due <= now);
        for (_, to, bytes) in self.queue.drain(..ready) {
            send(udp, to, &bytes);
        }
    }
}

fn send(udp: &Udp, to: SocketAddr, bytes: &[u8]) {
    if let Err(error) = udp.send_to(bytes, to) {
        tracing::debug!(%to, %error, "UDP 보내기 실패 (잃은 패킷으로 본다)");
    }
}

/// 게임 버전 구분 번호: 다른 번호끼리는 연결되지 않는다 (같은 게임·같은 프로토콜끼리만).
#[must_use]
pub fn protocol_id(game: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in game.bytes().chain(env!("CARGO_PKG_VERSION").bytes()) {
        h ^= u64::from(byte);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// 서버 UDP 소켓 (netcode 서버). 상대 번호 = netcode 클라이언트 번호.
pub struct UdpServerSocket {
    udp: Udp,
    netcode: NetcodeServer,
    outbox: Outbox,
    last: Duration,
    disconnects: Vec<PeerId>,
    buffer: Vec<u8>,
}

impl std::fmt::Debug for UdpServerSocket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UdpServerSocket")
            .field("addr", &self.udp.local_addr().ok())
            .field("clients", &self.netcode.connected_clients())
            .finish_non_exhaustive()
    }
}

impl UdpServerSocket {
    /// `addr`에 묶는다 (`0.0.0.0:5000`, 포트 0이면 자동 배정 → [`Socket::local_addr`]).
    ///
    /// # Errors
    /// 소켓을 묶지 못하면.
    pub fn bind(addr: SocketAddr, protocol_id: u64) -> Result<Self, UdpError> {
        let udp = Udp::bind(addr).map_err(|source| UdpError::Bind { addr, source })?;
        let local = udp.local_addr().unwrap_or(addr);
        let netcode = NetcodeServer::new(ServerConfig {
            current_time: engine_platform::clock::unix_time(),
            max_clients: MAX_CLIENTS,
            protocol_id,
            public_addresses: vec![local],
            authentication: ServerAuthentication::Unsecure,
        });
        Ok(Self {
            udp,
            netcode,
            outbox: Outbox::new(local.port().into()),
            last: Duration::ZERO,
            disconnects: Vec::new(),
            buffer: vec![0; MAX_DATAGRAM],
        })
    }
}

impl Socket for UdpServerSocket {
    fn send(&mut self, now: Duration, to: PeerId, bytes: &[u8]) {
        match self.netcode.generate_payload_packet(to, bytes) {
            Ok((addr, packet)) => {
                let packet = packet.to_vec();
                self.outbox.push(&self.udp, now, addr, &packet);
            }
            Err(error) => tracing::debug!(to, %error, "netcode 패킷을 만들 수 없음"),
        }
    }

    fn recv(&mut self, now: Duration, out: &mut Vec<(PeerId, Vec<u8>)>) {
        self.netcode.update(now.saturating_sub(self.last));
        self.last = now;
        let mut buffer = std::mem::take(&mut self.buffer);
        while let Some((len, addr)) = self.udp.recv_from(&mut buffer) {
            let Some(packet) = buffer.get_mut(..len) else {
                continue;
            };
            // 결과가 netcode 안 버퍼를 빌리므로 복사해 두고 처리한다
            let result = owned(self.netcode.process_packet(addr, packet));
            self.handle_owned(now, result, out);
        }
        self.buffer = buffer;
        for client_id in self.netcode.clients_id() {
            let result = owned(self.netcode.update_client(client_id));
            self.handle_owned(now, result, out);
        }
        self.outbox.flush(&self.udp, now);
    }

    fn take_disconnects(&mut self) -> Vec<PeerId> {
        std::mem::take(&mut self.disconnects)
    }

    fn disconnect(&mut self, now: Duration, peer: PeerId) {
        // netcode 슬롯을 비우고 끊기 패킷을 보낸다 (안 하면 슬롯이 남아 MAX_CLIENTS를 갉아먹는다)
        let result = owned(self.netcode.disconnect(peer));
        self.handle_owned(now, result, &mut Vec::new());
        self.outbox.flush(&self.udp, now);
    }

    fn local_addr(&self) -> Option<SocketAddr> {
        self.udp.local_addr().ok()
    }

    fn set_conditioner(&mut self, conditioner: LinkConditioner) -> bool {
        self.outbox.link.conditioner = conditioner;
        true
    }
}

/// [`ServerResult`]을 빌림 없이 (netcode 버퍼에서 복사).
enum Owned {
    None,
    Send(SocketAddr, Vec<u8>),
    Payload(PeerId, Vec<u8>),
    Connected(PeerId, SocketAddr, Vec<u8>),
    Disconnected(PeerId, SocketAddr, Option<Vec<u8>>),
}

fn owned(result: ServerResult<'_, '_>) -> Owned {
    match result {
        ServerResult::None => Owned::None,
        ServerResult::PacketToSend { addr, payload } => Owned::Send(addr, payload.to_vec()),
        ServerResult::Payload { client_id, payload } => Owned::Payload(client_id, payload.to_vec()),
        ServerResult::ClientConnected {
            client_id,
            addr,
            payload,
            ..
        } => Owned::Connected(client_id, addr, payload.to_vec()),
        ServerResult::ClientDisconnected {
            client_id,
            addr,
            payload,
        } => Owned::Disconnected(client_id, addr, payload.map(|p| p.to_vec())),
    }
}

impl UdpServerSocket {
    fn handle_owned(&mut self, now: Duration, result: Owned, out: &mut Vec<(PeerId, Vec<u8>)>) {
        match result {
            Owned::None => {}
            Owned::Send(addr, payload) => self.outbox.push(&self.udp, now, addr, &payload),
            Owned::Payload(client_id, payload) => out.push((client_id, payload)),
            Owned::Connected(client_id, addr, payload) => {
                tracing::info!(client_id, %addr, "UDP 클라이언트 연결");
                self.outbox.push(&self.udp, now, addr, &payload);
                out.push((client_id, Vec::new())); // 인사 → ServerEndpoint가 renet 연결을 만든다
            }
            Owned::Disconnected(client_id, addr, payload) => {
                tracing::info!(client_id, %addr, "UDP 클라이언트 끊김");
                if let Some(payload) = payload {
                    self.outbox.push(&self.udp, now, addr, &payload);
                }
                self.disconnects.push(client_id);
            }
        }
    }
}

/// 클라이언트 UDP 소켓 (netcode 클라이언트). 서버는 [`SERVER_PEER`].
pub struct UdpClientSocket {
    udp: Udp,
    netcode: NetcodeClient,
    server: SocketAddr,
    outbox: Outbox,
    last: Duration,
    buffer: Vec<u8>,
}

impl std::fmt::Debug for UdpClientSocket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UdpClientSocket")
            .field("server", &self.server)
            .field("connected", &self.netcode.is_connected())
            .finish_non_exhaustive()
    }
}

impl UdpClientSocket {
    /// 서버에 연결을 시작한다 (자기 쪽은 임의 포트). 클라이언트 번호는 무작위 (`seed`로 섞는다).
    ///
    /// # Errors
    /// 소켓을 묶지 못하거나 netcode 설정이 틀리면.
    pub fn connect(server: SocketAddr, protocol_id: u64, seed: u64) -> Result<Self, UdpError> {
        let any: SocketAddr = if server.is_ipv4() {
            SocketAddr::from(([0, 0, 0, 0], 0))
        } else {
            SocketAddr::from(([0u16; 8], 0))
        };
        let udp = Udp::bind(any).map_err(|source| UdpError::Bind { addr: any, source })?;
        let now = engine_platform::clock::unix_time();
        // 번호가 겹치면 서버가 거부한다 → 시각·포트·시드를 섞어 무작위로
        let port = udp.local_addr().map_or(0, |a| a.port());
        let mut rng =
            Rng::new(seed ^ u64::from(port).rotate_left(17) ^ u64::from(now.subsec_nanos()));
        let client_id = rng.next_u64() | 1;
        let netcode = NetcodeClient::new(
            now,
            ClientAuthentication::Unsecure {
                protocol_id,
                client_id,
                server_addr: server,
                user_data: None,
            },
        )
        .map_err(|e| UdpError::Netcode(e.to_string()))?;
        Ok(Self {
            udp,
            netcode,
            server,
            outbox: Outbox::new(client_id),
            last: Duration::ZERO,
            buffer: vec![0; MAX_DATAGRAM],
        })
    }

    /// netcode 클라이언트 번호 (서버의 `Owner::client`).
    #[must_use]
    pub fn client_id(&self) -> u64 {
        self.netcode.client_id()
    }
}

impl Socket for UdpClientSocket {
    fn send(&mut self, now: Duration, _to: PeerId, bytes: &[u8]) {
        if !self.netcode.is_connected() {
            return;
        }
        match self.netcode.generate_payload_packet(bytes) {
            Ok((addr, packet)) => {
                let packet = packet.to_vec();
                self.outbox.push(&self.udp, now, addr, &packet);
            }
            Err(error) => tracing::debug!(%error, "netcode 패킷을 만들 수 없음"),
        }
    }

    fn recv(&mut self, now: Duration, out: &mut Vec<(PeerId, Vec<u8>)>) {
        let step = owned_update(self.netcode.update(now.saturating_sub(self.last)));
        self.last = now;
        if let Some((addr, packet)) = step {
            self.outbox.push(&self.udp, now, addr, &packet);
        }
        let mut buffer = std::mem::take(&mut self.buffer);
        while let Some((len, addr)) = self.udp.recv_from(&mut buffer) {
            if addr != self.server {
                continue;
            }
            let Some(packet) = buffer.get_mut(..len) else {
                continue;
            };
            if let Some(payload) = self.netcode.process_packet(packet) {
                out.push((SERVER_PEER, payload.to_vec()));
            }
        }
        self.buffer = buffer;
        self.outbox.flush(&self.udp, now);
    }

    fn is_connected(&self) -> bool {
        self.netcode.is_connected()
    }

    fn is_disconnected(&self) -> bool {
        self.netcode.is_disconnected()
    }

    fn disconnect(&mut self, now: Duration, _peer: PeerId) {
        if self.netcode.is_disconnected() {
            return;
        }
        match self.netcode.disconnect() {
            Ok((addr, packet)) => {
                let packet = packet.to_vec();
                self.outbox.push(&self.udp, now, addr, &packet);
                self.outbox.flush(&self.udp, now);
            }
            Err(error) => tracing::debug!(%error, "netcode 끊기 패킷을 만들 수 없음"),
        }
    }

    fn local_addr(&self) -> Option<SocketAddr> {
        self.udp.local_addr().ok()
    }

    fn set_conditioner(&mut self, conditioner: LinkConditioner) -> bool {
        self.outbox.link.conditioner = conditioner;
        true
    }
}

fn owned_update(step: Option<(&mut [u8], SocketAddr)>) -> Option<(SocketAddr, Vec<u8>)> {
    step.map(|(packet, addr)| (addr, packet.to_vec()))
}
