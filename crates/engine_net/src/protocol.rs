//! 복제 메시지 형식 (서버 ↔ 클라이언트). 모든 정수는 varint, 이름은 사전 번호, 값은 [`codec`](crate::codec).
//!
//! ```text
//! Updates  (신뢰·순서)  tick, n, [op]           op = Welcome(사전 해시, 클라이언트 ID) | Spawn(id, 이름?) | Despawn(id)
//!                                                     | Insert(id, 컴포넌트, 값) | Remove(id, 컴포넌트)
//! Mutations (비신뢰)    tick, updates, input_ack, chunk, n, [(id, 컴포넌트, 값)]
//!                       input_ack = 서버가 이 클라이언트의 입력을 몇 번까지 처리했는지 (예측 보정의 기준)
//!                       updates = 이 조각의 값을 적용하기 전에 받아야 하는 Updates 메시지 수 = 조각 안 컴포넌트들을 **넣은**
//!                       Updates 중 가장 늦은 것 (스폰보다 값이 먼저 오면 보류). 다른 엔티티의 스폰이 재전송을 기다려도 막히지 않는다
//!                       바뀐 값이 없어도 프레임마다 빈 조각 하나를 보낸다 (클라이언트가 서버 틱을 알게 = 보간 시계)
//! Input    (비신뢰)     Ack: n, [(tick, chunk)]   받은 Mutations 조각 확인 → 서버가 "클라이언트가 가진 값"을 갱신
//!                       Input: 최신 번호, n, [(dt, 값)] (최신부터, 최근 몇 개를 겹쳐 보내 손실에 대비)
//! ```

use engine_reflect::Value;

use crate::NetId;
use crate::codec::{DecodeError, Dictionary, Reader, encode, write_name, write_str, write_varint};

/// 비신뢰 메시지 한 조각의 최대 크기 (UDP 한 패킷에 들어가게, MTU 1200 여유).
pub const MAX_CHUNK: usize = 1100;

/// 구조 변경.
#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    /// 연결 직후 첫 메시지: 사전 해시 (다르면 서로 다른 바이너리)
    Welcome {
        /// [`Dictionary::hash`]
        dict_hash: u64,
        /// 서버가 이 클라이언트를 부르는 번호 (`Owner::client`와 비교)
        client_id: u64,
    },
    /// 엔티티 생성
    Spawn {
        /// 네트워크 ID
        id: NetId,
        /// `Name` (조사용)
        name: Option<String>,
    },
    /// 엔티티 삭제
    Despawn {
        /// 네트워크 ID
        id: NetId,
    },
    /// 컴포넌트 넣기 (또는 값 전체 교체)
    Insert {
        /// 네트워크 ID
        id: NetId,
        /// 컴포넌트 이름 (등록 이름)
        component: String,
        /// 값
        value: Value,
    },
    /// 컴포넌트 떼기
    Remove {
        /// 네트워크 ID
        id: NetId,
        /// 컴포넌트 이름
        component: String,
    },
}

mod op {
    pub const WELCOME: u8 = 0;
    pub const SPAWN: u8 = 1;
    pub const DESPAWN: u8 = 2;
    pub const INSERT: u8 = 3;
    pub const REMOVE: u8 = 4;
}

/// Updates 메시지를 만든다 (값은 이미 인코딩한 바이트로 받는다 — 서버는 비교용으로 바이트를 갖고 있다).
#[derive(Debug, Default)]
pub struct UpdateWriter {
    ops: Vec<u8>,
    count: u64,
}

impl UpdateWriter {
    /// 비었는지.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// 환영.
    pub fn welcome(&mut self, dict_hash: u64, client_id: u64) {
        self.ops.push(op::WELCOME);
        self.ops.extend_from_slice(&dict_hash.to_le_bytes());
        write_varint(&mut self.ops, u128::from(client_id));
        self.count += 1;
    }

    /// 생성.
    pub fn spawn(&mut self, id: NetId, name: Option<&str>) {
        self.ops.push(op::SPAWN);
        write_varint(&mut self.ops, u128::from(id.0));
        match name {
            Some(name) => {
                self.ops.push(1);
                write_str(&mut self.ops, name);
            }
            None => self.ops.push(0),
        }
        self.count += 1;
    }

    /// 삭제.
    pub fn despawn(&mut self, id: NetId) {
        self.ops.push(op::DESPAWN);
        write_varint(&mut self.ops, u128::from(id.0));
        self.count += 1;
    }

    /// 넣기 (`value`는 인코딩된 바이트).
    pub fn insert(&mut self, dict: &Dictionary, id: NetId, component: &str, value: &[u8]) {
        self.ops.push(op::INSERT);
        write_varint(&mut self.ops, u128::from(id.0));
        write_name(&mut self.ops, dict, component);
        self.ops.extend_from_slice(value);
        self.count += 1;
    }

    /// 떼기.
    pub fn remove(&mut self, dict: &Dictionary, id: NetId, component: &str) {
        self.ops.push(op::REMOVE);
        write_varint(&mut self.ops, u128::from(id.0));
        write_name(&mut self.ops, dict, component);
        self.count += 1;
    }

    /// 메시지 바이트.
    #[must_use]
    pub fn finish(self, tick: u64) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.ops.len() + 8);
        write_varint(&mut out, u128::from(tick));
        write_varint(&mut out, u128::from(self.count));
        out.extend_from_slice(&self.ops);
        out
    }
}

fn net_id(reader: &mut Reader<'_>) -> Result<NetId, DecodeError> {
    u32::try_from(reader.varint()?)
        .map(NetId)
        .map_err(|_| DecodeError::Overflow)
}

/// Updates 메시지를 읽는다: (tick, ops).
///
/// # Errors
/// 깨졌으면 [`DecodeError`].
pub fn read_updates(bytes: &[u8], dict: &Dictionary) -> Result<(u64, Vec<Op>), DecodeError> {
    let mut r = Reader::new(bytes, dict);
    let tick = r.varint_u64()?;
    let count = r.varint_u64()?;
    let mut ops = Vec::new();
    for _ in 0..count {
        ops.push(match r.byte()? {
            op::WELCOME => {
                let mut hash = [0u8; 8];
                hash.copy_from_slice(r.take(8)?);
                Op::Welcome {
                    dict_hash: u64::from_le_bytes(hash),
                    client_id: r.varint_u64()?,
                }
            }
            op::SPAWN => {
                let id = net_id(&mut r)?;
                let name = match r.byte()? {
                    0 => None,
                    _ => Some(r.string()?),
                };
                Op::Spawn { id, name }
            }
            op::DESPAWN => Op::Despawn {
                id: net_id(&mut r)?,
            },
            op::INSERT => Op::Insert {
                id: net_id(&mut r)?,
                component: r.name()?,
                value: r.value(0)?,
            },
            op::REMOVE => Op::Remove {
                id: net_id(&mut r)?,
                component: r.name()?,
            },
            other => return Err(DecodeError::BadTag(other)),
        });
    }
    if r.remaining() > 0 {
        return Err(DecodeError::Trailing(r.remaining()));
    }
    Ok((tick, ops))
}

/// Mutations 조각의 값들: (엔티티, 컴포넌트, 값).
pub type MutationValues = Vec<(NetId, String, Value)>;

/// Mutations 메시지 머리말.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MutationHeader {
    /// 서버 틱
    pub tick: u64,
    /// 먼저 적용해야 하는 Updates 메시지 수
    pub updates: u64,
    /// 서버가 처리한 이 클라이언트의 마지막 입력 번호
    pub input_ack: u64,
    /// 같은 틱 안의 조각 번호
    pub chunk: u32,
}

/// Mutations 조각들을 만든다 (조각마다 [`MAX_CHUNK`] 이하).
#[derive(Debug)]
pub struct MutationWriter {
    tick: u64,
    input_ack: u64,
    /// (본문, 값 수, 필요한 Updates 수)
    chunks: Vec<(Vec<u8>, u64, u64)>,
}

impl MutationWriter {
    /// 틱과 처리한 입력 번호.
    #[must_use]
    pub fn new(tick: u64, input_ack: u64) -> Self {
        Self {
            tick,
            input_ack,
            chunks: Vec::new(),
        }
    }

    /// 값 하나를 더하고, 들어간 조각 번호를 돌려준다. `requires` = 이 컴포넌트를 넣은 Updates 메시지 번호.
    pub fn push(
        &mut self,
        dict: &Dictionary,
        id: NetId,
        component: &str,
        value: &[u8],
        requires: u64,
    ) -> u32 {
        let mut entry = Vec::with_capacity(value.len() + 8);
        write_varint(&mut entry, u128::from(id.0));
        write_name(&mut entry, dict, component);
        entry.extend_from_slice(value);
        let fits = self
            .chunks
            .last()
            .is_some_and(|(body, _, _)| body.len() + entry.len() <= MAX_CHUNK);
        if !fits {
            self.chunks.push((Vec::new(), 0, 0));
        }
        let index = self.chunks.len() - 1;
        if let Some((body, count, needs)) = self.chunks.last_mut() {
            body.extend_from_slice(&entry);
            *count += 1;
            *needs = (*needs).max(requires);
        }
        u32::try_from(index).unwrap_or(u32::MAX)
    }

    /// 조각 메시지들. 값이 없으면 빈 조각 하나 (틱 알림).
    #[must_use]
    pub fn finish(mut self) -> Vec<Vec<u8>> {
        if self.chunks.is_empty() {
            self.chunks.push((Vec::new(), 0, 0));
        }
        self.chunks
            .into_iter()
            .enumerate()
            .map(|(chunk, (body, count, needs))| {
                let mut out = Vec::with_capacity(body.len() + 16);
                write_varint(&mut out, u128::from(self.tick));
                write_varint(&mut out, u128::from(needs));
                write_varint(&mut out, u128::from(self.input_ack));
                write_varint(&mut out, chunk as u128);
                write_varint(&mut out, u128::from(count));
                out.extend_from_slice(&body);
                out
            })
            .collect()
    }
}

/// Mutations 조각을 읽는다.
///
/// # Errors
/// 깨졌으면 [`DecodeError`].
pub fn read_mutations(
    bytes: &[u8],
    dict: &Dictionary,
) -> Result<(MutationHeader, MutationValues), DecodeError> {
    let mut r = Reader::new(bytes, dict);
    let header = MutationHeader {
        tick: r.varint_u64()?,
        updates: r.varint_u64()?,
        input_ack: r.varint_u64()?,
        chunk: u32::try_from(r.varint()?).map_err(|_| DecodeError::Overflow)?,
    };
    let count = r.varint_u64()?;
    let mut values = Vec::new();
    for _ in 0..count {
        let id = net_id(&mut r)?;
        let component = r.name()?;
        values.push((id, component, r.value(0)?));
    }
    if r.remaining() > 0 {
        return Err(DecodeError::Trailing(r.remaining()));
    }
    Ok((header, values))
}

/// 클라이언트 → 서버 Input 채널 메시지 종류.
mod input {
    pub const ACK: u8 = 0;
    pub const INPUT: u8 = 1;
}

/// Input 채널 메시지.
#[derive(Debug, Clone, PartialEq)]
pub enum ClientMessage {
    /// 받은 Mutations 조각 확인
    Acks(Vec<(u64, u32)>),
    /// 입력: (가장 최근 번호, 최신부터 [(dt, 값)])
    Inputs(u64, Vec<(f32, Value)>),
}

/// 입력 메시지 (`inputs`는 (그 입력의 프레임 시간, 인코딩된 값), 최신부터).
#[must_use]
pub fn write_inputs(latest: u64, inputs: &[(f32, &[u8])]) -> Vec<u8> {
    let mut out = vec![input::INPUT];
    write_varint(&mut out, u128::from(latest));
    write_varint(&mut out, inputs.len() as u128);
    for (dt, bytes) in inputs {
        out.extend_from_slice(&dt.to_bits().to_le_bytes());
        out.extend_from_slice(bytes);
    }
    out
}

/// 클라이언트 메시지를 읽는다.
///
/// # Errors
/// 깨졌으면 [`DecodeError`].
pub fn read_client_message(bytes: &[u8], dict: &Dictionary) -> Result<ClientMessage, DecodeError> {
    if bytes.first() == Some(&input::INPUT) {
        let mut r = Reader::new(bytes, dict);
        r.byte()?;
        let latest = r.varint_u64()?;
        let count = r.varint_u64()?;
        let mut values = Vec::new();
        for _ in 0..count.min(64) {
            let mut dt = [0u8; 4];
            dt.copy_from_slice(r.take(4)?);
            values.push((f32::from_bits(u32::from_le_bytes(dt)), r.value(0)?));
        }
        return Ok(ClientMessage::Inputs(latest, values));
    }
    read_acks(bytes).map(ClientMessage::Acks)
}

/// 받은 Mutations 조각 확인 메시지.
#[must_use]
pub fn write_acks(acks: &[(u64, u32)]) -> Vec<u8> {
    let mut out = vec![input::ACK];
    write_varint(&mut out, acks.len() as u128);
    for (tick, chunk) in acks {
        write_varint(&mut out, u128::from(*tick));
        write_varint(&mut out, u128::from(*chunk));
    }
    out
}

/// 확인 메시지를 읽는다.
///
/// # Errors
/// 깨졌으면 [`DecodeError`].
pub fn read_acks(bytes: &[u8]) -> Result<Vec<(u64, u32)>, DecodeError> {
    let dict = Dictionary::default();
    let mut r = Reader::new(bytes, &dict);
    match r.byte()? {
        input::ACK => {}
        other => return Err(DecodeError::BadTag(other)),
    }
    let count = r.varint_u64()?;
    let mut acks = Vec::new();
    for _ in 0..count.min(4096) {
        let tick = r.varint_u64()?;
        let chunk = u32::try_from(r.varint()?).map_err(|_| DecodeError::Overflow)?;
        acks.push((tick, chunk));
    }
    Ok(acks)
}

/// 값 하나를 바이트로 (서버가 비교·전송에 쓴다).
#[must_use]
pub fn value_bytes(value: &Value, dict: &Dictionary) -> Vec<u8> {
    let mut out = Vec::new();
    encode(value, dict, &mut out);
    out
}
