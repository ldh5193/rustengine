//! 클라이언트 쪽 복제: 서버 메시지를 월드에 적용한다 (UE: 클라이언트의 복제된 액터 — 권한 없음, 받은 값만 반영).
//!
//! - Updates(신뢰·순서)는 받은 순서대로 바로 적용한다.
//! - Mutations(비신뢰)는 머리말의 `updates`만큼 Updates를 적용한 뒤에 적용한다 (스폰보다 값이 먼저 온 경우 보류).
//!   컴포넌트마다 마지막으로 적용한 틱보다 **새로운** 값만 쓴다 (늦게 도착한 옛 값 무시).
//! - 받은 Mutations 조각마다 확인(ack)을 서버로 보낸다.

use std::collections::{BTreeMap, HashMap};

use engine_ecs::{Entity, Name, World};
use engine_reflect::Value;
use engine_scene::TypeRegistry;

use crate::codec::Dictionary;
use crate::protocol::{
    MutationHeader, MutationValues, Op, read_mutations, read_updates, write_acks,
};
use crate::server::dictionary;
use crate::{ClientChannel, ClientEndpoint, NetId, Replicated, ServerChannel};

/// 보류할 수 있는 Mutations 조각 수 (넘으면 오래된 것부터 버린다).
const MAX_BUFFERED: usize = 256;

/// 클라이언트 리소스: 끝점 + 서버 엔티티 대응표. 게임은 `insert_resource(NetClient::new(endpoint))`로 클라이언트가 된다.
#[derive(Debug)]
pub struct NetClient {
    /// 끝점
    pub endpoint: ClientEndpoint,
    dict: Option<Dictionary>,
    map: BTreeMap<NetId, Entity>,
    /// (엔티티, 컴포넌트) → 마지막으로 적용한 서버 틱
    applied: HashMap<(NetId, String), u64>,
    updates_applied: u64,
    buffered: Vec<(MutationHeader, MutationValues)>,
    server_tick: u64,
    /// 서버 사전이 다르다 (서로 다른 바이너리) → 복제를 멈춘다
    pub mismatch: bool,
    /// 누적 통계
    pub stats: ClientStats,
}

/// 클라이언트 통계.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ClientStats {
    /// 적용한 Updates 메시지
    pub updates: u64,
    /// 적용한 값
    pub mutations: u64,
    /// 옛 값이라 버린 것
    pub stale: u64,
    /// 스폰 전이라 보류했던 조각
    pub buffered: u64,
    /// 적용 실패 (모르는 컴포넌트·값 모양)
    pub errors: u64,
}

impl NetClient {
    /// 끝점으로 만든다.
    #[must_use]
    pub fn new(endpoint: ClientEndpoint) -> Self {
        Self {
            endpoint,
            dict: None,
            map: BTreeMap::new(),
            applied: HashMap::new(),
            updates_applied: 0,
            buffered: Vec::new(),
            server_tick: 0,
            mismatch: false,
            stats: ClientStats::default(),
        }
    }

    /// 서버 `NetId`에 대응하는 로컬 엔티티.
    #[must_use]
    pub fn entity(&self, id: NetId) -> Option<Entity> {
        self.map.get(&id).copied()
    }

    /// 대응표 전체 (`NetId` 순).
    pub fn entities(&self) -> impl Iterator<Item = (NetId, Entity)> + '_ {
        self.map.iter().map(|(id, e)| (*id, *e))
    }

    /// 마지막으로 받은 서버 틱.
    #[must_use]
    pub fn server_tick(&self) -> u64 {
        self.server_tick
    }
}

/// `Stage::First`: 받은 메시지를 월드에 적용하고 확인을 보낸다.
pub(crate) fn client_receive(world: &mut World) {
    let dt = crate::frame_delta(world);
    let Some(mut client) = world.remove_resource::<NetClient>() else {
        return;
    };
    let Some(registry) = world.remove_resource::<TypeRegistry>() else {
        world.insert_resource(client);
        return;
    };
    client.endpoint.receive(dt);
    let dict = client.dict.take().unwrap_or_else(|| dictionary(&registry));
    while let Some(message) = client
        .endpoint
        .renet
        .receive_message(ServerChannel::Updates)
    {
        match read_updates(&message, &dict) {
            Ok((tick, ops)) => {
                client.server_tick = client.server_tick.max(tick);
                for op in ops {
                    apply_op(world, &registry, &dict, &mut client, tick, op);
                }
                client.updates_applied += 1;
                client.stats.updates += 1;
            }
            Err(error) => {
                client.stats.errors += 1;
                tracing::warn!(%error, "깨진 Updates 메시지");
            }
        }
    }
    let mut acks = Vec::new();
    while let Some(message) = client
        .endpoint
        .renet
        .receive_message(ServerChannel::Mutations)
    {
        match read_mutations(&message, &dict) {
            Ok((header, values)) => {
                acks.push((header.tick, header.chunk));
                client.server_tick = client.server_tick.max(header.tick);
                if header.updates > client.updates_applied {
                    client.stats.buffered += 1;
                    client.buffered.push((header, values));
                } else if !client.mismatch {
                    apply_values(world, &registry, &mut client, header.tick, values);
                }
            }
            Err(error) => {
                client.stats.errors += 1;
                tracing::debug!(%error, "깨진 Mutations 조각");
            }
        }
    }
    // 보류했던 조각 중 이제 적용할 수 있는 것 (틱 순)
    let ready = client.updates_applied;
    let (now, later): (Vec<_>, Vec<_>) = std::mem::take(&mut client.buffered)
        .into_iter()
        .partition(|(h, _)| h.updates <= ready);
    client.buffered = later;
    let excess = client.buffered.len().saturating_sub(MAX_BUFFERED);
    client.buffered.drain(..excess);
    let mut now = now;
    now.sort_by_key(|(h, _)| (h.tick, h.chunk));
    for (header, values) in now {
        if !client.mismatch {
            apply_values(world, &registry, &mut client, header.tick, values);
        }
    }
    if !acks.is_empty() {
        client
            .endpoint
            .renet
            .send_message(ClientChannel::Input, write_acks(&acks));
    }
    client.dict = Some(dict);
    world.insert_resource(registry);
    world.insert_resource(client);
}

/// `Stage::Last`: 쌓인 메시지를 보낸다.
pub(crate) fn client_send(world: &mut World) {
    if let Some(client) = world.resource_mut::<NetClient>() {
        client.endpoint.flush();
    }
}

fn apply_op(
    world: &mut World,
    registry: &TypeRegistry,
    dict: &Dictionary,
    client: &mut NetClient,
    tick: u64,
    op: Op,
) {
    match op {
        Op::Welcome { dict_hash } => {
            client.mismatch = dict_hash != dict.hash();
            if client.mismatch {
                tracing::error!(
                    server = dict_hash,
                    client = dict.hash(),
                    "서버와 컴포넌트 등록이 다릅니다 (같은 게임 바이너리인지 확인) — 복제를 멈춥니다"
                );
            }
        }
        _ if client.mismatch => {}
        Op::Spawn { id, name } => {
            let entity = match name {
                Some(name) => world.spawn((id, Replicated, Name::new(name))),
                None => world.spawn((id, Replicated)),
            };
            client.map.insert(id, entity);
        }
        Op::Despawn { id } => {
            if let Some(entity) = client.map.remove(&id) {
                world.despawn(entity);
            }
            client.applied.retain(|(n, _), _| *n != id);
        }
        Op::Insert {
            id,
            component,
            value,
        } => {
            if write(world, registry, client, id, &component, &value) {
                client.applied.insert((id, component), tick);
            }
        }
        Op::Remove { id, component } => {
            if let (Some(entity), Some(registration)) =
                (client.map.get(&id), registry.get(&component))
            {
                registration.remove(world, *entity);
            }
            client.applied.remove(&(id, component));
        }
    }
}

fn apply_values(
    world: &mut World,
    registry: &TypeRegistry,
    client: &mut NetClient,
    tick: u64,
    values: MutationValues,
) {
    for (id, component, value) in values {
        let key = (id, component);
        if client.applied.get(&key).is_some_and(|t| *t >= tick) || !client.map.contains_key(&id) {
            client.stats.stale += 1;
            continue;
        }
        if write(world, registry, client, id, &key.1, &value) {
            client.applied.insert(key, tick);
            client.stats.mutations += 1;
        }
    }
}

fn write(
    world: &mut World,
    registry: &TypeRegistry,
    client: &mut NetClient,
    id: NetId,
    component: &str,
    value: &Value,
) -> bool {
    let (Some(entity), Some(registration)) = (client.map.get(&id), registry.get(component)) else {
        client.stats.errors += 1;
        return false;
    };
    match registration.insert(world, *entity, value) {
        Ok(()) => true,
        Err(error) => {
            client.stats.errors += 1;
            tracing::warn!(%id, component, %error, "복제 값을 쓸 수 없습니다");
            false
        }
    }
}
