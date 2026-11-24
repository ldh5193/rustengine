//! 복제 메시지 형식 (서버 ↔ 클라이언트). 모든 정수는 varint, 이름은 사전 번호, 값은 [`codec`](crate::codec).
//!
//! ```text
//! Updates  (신뢰·순서)  tick, n, [op]           op = Welcome(사전 해시) | Spawn(id, 이름?) | Despawn(id)
//!                                                     | Insert(id, 컴포넌트, 값) | Remove(id, 컴포넌트)
//! Mutations (비신뢰)    tick, updates, chunk, n, [(id, 컴포넌트, 값)]
//!                       updates = 이 값을 적용하기 전에 받아야 하는 Updates 메시지 수 (스폰보다 값이 먼저 오면 보류)
//! Input    (비신뢰)     kind=Ack, n, [(tick, chunk)]   받은 Mutations 조각 확인 → 서버가 "클라이언트가 가진 값"을 갱신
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
    pub fn welcome(&mut self, dict_hash: u64) {
        self.ops.push(op::WELCOME);
        self.ops.extend_from_slice(&dict_hash.to_le_bytes());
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
    /// 같은 틱 안의 조각 번호
    pub chunk: u32,
}

/// Mutations 조각들을 만든다 (조각마다 [`MAX_CHUNK`] 이하).
#[derive(Debug)]
pub struct MutationWriter {
    tick: u64,
    updates: u64,
    chunks: Vec<(Vec<u8>, u64)>,
}

impl MutationWriter {
    /// 틱과 선행 Updates 수.
    #[must_use]
    pub fn new(tick: u64, updates: u64) -> Self {
        Self {
            tick,
            updates,
            chunks: Vec::new(),
        }
    }

    /// 값 하나를 더하고, 들어간 조각 번호를 돌려준다.
    pub fn push(&mut self, dict: &Dictionary, id: NetId, component: &str, value: &[u8]) -> u32 {
        let mut entry = Vec::with_capacity(value.len() + 8);
        write_varint(&mut entry, u128::from(id.0));
        write_name(&mut entry, dict, component);
        entry.extend_from_slice(value);
        let fits = self
            .chunks
            .last()
            .is_some_and(|(body, _)| body.len() + entry.len() <= MAX_CHUNK);
        if !fits {
            self.chunks.push((Vec::new(), 0));
        }
        let index = self.chunks.len() - 1;
        if let Some((body, count)) = self.chunks.last_mut() {
            body.extend_from_slice(&entry);
            *count += 1;
        }
        u32::try_from(index).unwrap_or(u32::MAX)
    }

    /// 조각 메시지들.
    #[must_use]
    pub fn finish(self) -> Vec<Vec<u8>> {
        self.chunks
            .into_iter()
            .enumerate()
            .map(|(chunk, (body, count))| {
                let mut out = Vec::with_capacity(body.len() + 16);
                write_varint(&mut out, u128::from(self.tick));
                write_varint(&mut out, u128::from(self.updates));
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
