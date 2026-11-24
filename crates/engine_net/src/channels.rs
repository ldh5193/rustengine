//! 채널 구성 (`bevy_replicon`의 2채널 구조 + 입력·클라이언트 이벤트).
//!
//! | 방향 | 채널 | 보장 | 실어 보내는 것 | UE 대응 |
//! |---|---|---|---|---|
//! | 서버 → 클라이언트 | [`ServerChannel::Updates`] | 신뢰·순서 | 스폰·디스폰·컴포넌트 삽입·제거, 서버 이벤트 | 액터 채널 열기·닫기, Reliable RPC |
//! | 서버 → 클라이언트 | [`ServerChannel::Mutations`] | 비신뢰 | 바뀐 컴포넌트 값 (잃으면 다음 값이 덮는다) | 속성 복제 |
//! | 클라이언트 → 서버 | [`ClientChannel::Input`] | 비신뢰 | 입력 (최근 몇 틱 중복) | ServerMove |
//! | 클라이언트 → 서버 | [`ClientChannel::Events`] | 신뢰·순서 | 클라이언트 이벤트 (채팅, 준비 완료) | Server Reliable RPC |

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

/// 신뢰 채널 재전송 간격. 왕복 지연(최대 수백 ms)보다 짧으면 불필요한 재전송, 길면 손실 회복이 늦다.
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
