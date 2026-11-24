//! 멀티플레이 (M8, 계획 `docs/plans/multiplayer.md`).
//!
//! 서버 권한 + 클라이언트 예측. 신뢰성 계층(ack·재전송·조각화)은 `renet` 코어, 나머지는 직접 구현한다.
//!
//! N0 (이 단계): 전송과 직렬화.
//! - [`codec`]: `engine_reflect::Value` ↔ 바이너리 (비트 보존)
//! - [`LinkConditioner`]: 지연·지터·버스트 손실·중복 (시드 고정)
//! - [`MemoryNetwork`]: 프로세스 안 가상 네트워크 → [`ServerEndpoint`]·[`ClientEndpoint`]
//! - [`connection_config`]: 채널 구성 (Updates·Mutations / Input·Events)

mod channels;
pub mod codec;
mod conditioner;
mod transport;

pub use channels::{CHANNEL_MEMORY, ClientChannel, RESEND, ServerChannel, connection_config};
pub use conditioner::{Link, LinkConditioner};
pub use renet;
pub use transport::{
    ClientEndpoint, LinkStats, MemoryNetwork, MemorySocket, PeerId, ServerEndpoint, Socket,
};

#[cfg(test)]
mod tests;
