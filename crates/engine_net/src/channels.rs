//! 채널 구성: 서버 → 클라이언트 2채널(신뢰 구조 변경·비신뢰 값), 클라이언트 → 서버 2채널(입력·이벤트).

use std::time::Duration;

use renet::{ChannelConfig, ConnectionConfig, SendType};

/// 서버가 보내는 채널.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServerChannel {
    /// 신뢰·순서: 구조 변경과 이벤트
    Updates,
    /// 비신뢰: 값 변경
    Mutations,
}

impl From<ServerChannel> for u8 {
    fn from(channel: ServerChannel) -> Self {
        channel as Self
    }
}

/// 클라이언트가 보내는 채널.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientChannel {
    /// 비신뢰: 입력
    Input,
    /// 신뢰·순서: 클라이언트 이벤트
    Events,
}

impl From<ClientChannel> for u8 {
    fn from(channel: ClientChannel) -> Self {
        channel as Self
    }
}

/// 신뢰 채널 재전송 간격.
pub const RESEND: Duration = Duration::from_millis(100);

/// 채널 하나가 ack 없이 붙들 수 있는 최대 바이트. 신뢰 채널은 넘치면 연결이 끊긴다.
pub const CHANNEL_MEMORY: usize = 5 * 1024 * 1024;

/// 엔진 기본 연결 설정.
#[must_use]
pub fn connection_config() -> ConnectionConfig {
    let reliable = |channel_id: u8| ChannelConfig {
        channel_id,
        max_memory_usage_bytes: CHANNEL_MEMORY,
        send_type: SendType::ReliableOrdered {
            resend_time: RESEND,
        },
    };
    let unreliable = |channel_id: u8| ChannelConfig {
        channel_id,
        max_memory_usage_bytes: CHANNEL_MEMORY,
        send_type: SendType::Unreliable,
    };
    ConnectionConfig {
        available_bytes_per_tick: 60_000,
        server_channels_config: vec![
            reliable(ServerChannel::Updates.into()),
            unreliable(ServerChannel::Mutations.into()),
        ],
        client_channels_config: vec![
            unreliable(ClientChannel::Input.into()),
            reliable(ClientChannel::Events.into()),
        ],
    }
}
