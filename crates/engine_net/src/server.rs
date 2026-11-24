//! 서버 쪽 복제 (UE: 액터 복제 — 서버가 권한을 갖고 바뀐 것만 클라이언트로).
//!
//! 프레임마다 (`Stage::Last`):
//! 1. `Replicated` 엔티티에 [`NetId`]를 붙이고 (재사용 없음), 사라진 것을 찾는다.
//! 2. 등록된 컴포넌트를 바이트로 만든다 (같은 값 = 같은 바이트 → 바이트 비교가 곧 변경 감지).
//! 3. 클라이언트마다:
//!    - 구조 변경(스폰·디스폰·넣기·떼기) → Updates (신뢰). 넣은 값은 곧바로 "클라이언트가 가진 값"으로 본다 (신뢰 채널이 보장).
//!    - 값 변경 → Mutations (비신뢰). **클라이언트가 확인(ack)한 값**과 다른 것만 보낸다 →
//!      잃어버린 값은 확인이 오지 않으므로 다음 프레임에 자동으로 다시 간다 (`bevy_replicon` 방식).

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

use engine_ecs::{Entity, Name, With, Without, World};
use engine_reflect::{Reflect, Value};
use engine_scene::TypeRegistry;
use renet::{ClientId, ServerEvent};

use crate::codec::Dictionary;
use crate::protocol::{
    ClientMessage, MutationWriter, UpdateWriter, read_client_message, value_bytes,
};
use crate::{ClientChannel, NetId, Replicated, ReplicationRules, ServerChannel, ServerEndpoint};

type Key = (NetId, &'static str);
/// 보낸 값들: (키, 바이트).
type Entries = Vec<(Key, Vec<u8>)>;

/// 확인 기록을 이만큼(틱) 지난 것은 버린다 (그 사이 확인이 안 왔으면 값이 다시 간다).
const PENDING_TICKS: u64 = 120;

#[derive(Debug, Default)]
struct ClientView {
    welcomed: bool,
    /// 클라이언트에 만들어진 엔티티와 그 컴포넌트
    spawned: BTreeMap<NetId, BTreeSet<&'static str>>,
    /// 클라이언트가 가진 것으로 확인된 값 (틱, 바이트)
    acked: HashMap<Key, (u64, Vec<u8>)>,
    /// 보냈지만 확인 전인 Mutations 조각: (틱, 조각) → 값들
    pending: BTreeMap<(u64, u32), Entries>,
    /// 보낸 Updates 메시지 수
    updates_sent: u64,
    /// 가장 최근 입력 (번호, 값)
    input: Option<(u64, Value)>,
    /// 아직 처리하지 않은 입력 (번호순): (번호, dt, 값)
    queue: VecDeque<(u64, f32, Value)>,
    /// 처리한 마지막 입력 번호 (클라이언트 예측 보정의 기준)
    processed: u64,
    /// 컴포넌트를 넣은 Updates 메시지 번호 (그 값 변경은 이 메시지 뒤에만 적용 가능)
    inserted_in: HashMap<Key, u64>,
}

/// 서버 리소스: 끝점 + 복제 상태. 게임은 `insert_resource(NetServer::new(endpoint))`로 서버가 된다.
#[derive(Debug)]
pub struct NetServer {
    /// 끝점 (renet 통계는 `endpoint.renet`)
    pub endpoint: ServerEndpoint,
    dict: Option<Dictionary>,
    tick: u64,
    next_id: u32,
    ids: BTreeMap<NetId, Entity>,
    clients: BTreeMap<ClientId, ClientView>,
    /// 누적 통계
    pub stats: ServerStats,
}

/// 서버 통계.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ServerStats {
    /// 보낸 Updates 메시지
    pub updates: u64,
    /// 보낸 Mutations 값
    pub mutations: u64,
    /// 확인 전에 **같은 값**을 다시 보낸 수 (값이 멈춘 뒤 확인이 올 때까지)
    pub resent: u64,
}

impl NetServer {
    /// 끝점으로 만든다.
    #[must_use]
    pub fn new(endpoint: ServerEndpoint) -> Self {
        Self {
            endpoint,
            dict: None,
            tick: 0,
            next_id: 1,
            ids: BTreeMap::new(),
            clients: BTreeMap::new(),
            stats: ServerStats::default(),
        }
    }

    /// 복제 중인 엔티티 (`NetId` 순).
    pub fn entities(&self) -> impl Iterator<Item = (NetId, Entity)> + '_ {
        self.ids.iter().map(|(id, e)| (*id, *e))
    }

    /// 연결된 클라이언트.
    #[must_use]
    pub fn clients(&self) -> Vec<ClientId> {
        self.clients.keys().copied().collect()
    }

    /// 보낸 틱 수.
    #[must_use]
    pub fn tick(&self) -> u64 {
        self.tick
    }

    /// 클라이언트의 가장 최근 입력 값.
    #[must_use]
    pub fn input_value(&self, client: ClientId) -> Option<&Value> {
        self.clients.get(&client)?.input.as_ref().map(|(_, v)| v)
    }

    /// 클라이언트의 가장 최근 입력 (게임 입력 타입으로). 아직 없거나 모양이 다르면 `None`.
    #[must_use]
    pub fn input<I: Reflect>(&self, client: ClientId) -> Option<I> {
        I::from_value(self.input_value(client)?).ok()
    }

    /// 아직 처리하지 않은 입력을 **순서대로 모두** 꺼낸다: (번호, 그 입력의 프레임 시간, 값).
    /// 꺼낸 마지막 번호가 클라이언트로 돌아가 예측 보정의 기준이 된다 (UE: `ServerMove`를 받은 순서대로 적용).
    /// 클라이언트 예측을 쓰는 이동은 이것으로, 사격 방향처럼 최신 값만 필요한 것은 [`Self::input`]으로.
    pub fn take_inputs<I: Reflect>(&mut self, client: ClientId) -> Vec<(u64, f32, I)> {
        let Some(view) = self.clients.get_mut(&client) else {
            return Vec::new();
        };
        let taken: Vec<(u64, f32, I)> = view
            .queue
            .drain(..)
            .filter_map(|(seq, dt, value)| Some((seq, dt, I::from_value(&value).ok()?)))
            .collect();
        if let Some((seq, _, _)) = taken.last() {
            view.processed = *seq;
        }
        taken
    }
}

pub(crate) fn dictionary(registry: &TypeRegistry) -> Dictionary {
    let mut names: Vec<String> = registry.iter().map(|r| r.name().to_owned()).collect();
    let types = Dictionary::from_types(registry.iter().map(|r| r.info().clone()));
    names.extend(types.names().iter().cloned());
    Dictionary::new(names)
}

/// `Stage::First`: 패킷 받기, 연결·끊김, 확인 처리.
pub(crate) fn server_receive(world: &mut World) {
    let dt = crate::frame_delta(world);
    let Some(mut server) = world.remove_resource::<NetServer>() else {
        return;
    };
    if server.dict.is_none()
        && let Some(registry) = world.resource::<TypeRegistry>()
    {
        server.dict = Some(dictionary(registry));
    }
    receive(&mut server, dt);
    world.insert_resource(server);
}

fn receive(server: &mut NetServer, dt: std::time::Duration) {
    server.endpoint.receive(dt);
    while let Some(event) = server.endpoint.renet.get_event() {
        match event {
            ServerEvent::ClientConnected { client_id } => {
                tracing::info!(client_id, "클라이언트 연결");
                server.clients.insert(client_id, ClientView::default());
            }
            ServerEvent::ClientDisconnected { client_id, reason } => {
                tracing::info!(client_id, %reason, "클라이언트 끊김");
                server.clients.remove(&client_id);
            }
        }
    }
    let ids: Vec<ClientId> = server.clients.keys().copied().collect();
    for client_id in ids {
        while let Some(message) = server
            .endpoint
            .renet
            .receive_message(client_id, ClientChannel::Input)
        {
            let dict = server.dict.as_ref();
            let Some(Ok(message)) = dict.map(|d| read_client_message(&message, d)) else {
                tracing::debug!(client_id, "깨진 클라이언트 메시지");
                continue;
            };
            let Some(view) = server.clients.get_mut(&client_id) else {
                continue;
            };
            match message {
                ClientMessage::Acks(acks) => apply_acks(view, &acks),
                ClientMessage::Inputs(latest, values) => queue_inputs(view, latest, values),
            }
        }
    }
}

/// 겹쳐 온 입력 중 처음 보는 것만 번호순으로 줄 세운다.
fn queue_inputs(view: &mut ClientView, latest: u64, values: Vec<(f32, Value)>) {
    /// 처리하지 않고 쌓아 둘 수 있는 입력 수 (넘으면 오래된 것부터 버린다)
    const MAX_QUEUED: usize = 64;
    let newest_known = view
        .queue
        .back()
        .map_or(view.processed, |(seq, _, _)| *seq)
        .max(view.processed);
    let count = values.len() as u64;
    let mut fresh: Vec<(u64, f32, Value)> = values
        .into_iter()
        .zip((0..count).map(|i| latest.saturating_sub(i)))
        .filter(|(_, seq)| *seq > newest_known)
        .map(|((dt, value), seq)| (seq, dt, value))
        .collect();
    fresh.reverse();
    if let Some((seq, _, value)) = fresh.last() {
        view.input = Some((*seq, value.clone()));
    }
    view.queue.extend(fresh);
    let excess = view.queue.len().saturating_sub(MAX_QUEUED);
    view.queue.drain(..excess);
}

fn apply_acks(view: &mut ClientView, acks: &[(u64, u32)]) {
    for &(tick, chunk) in acks {
        let Some(entries) = view.pending.remove(&(tick, chunk)) else {
            continue;
        };
        for (key, bytes) in entries {
            let alive = view.spawned.get(&key.0).is_some_and(|c| c.contains(key.1));
            if !alive {
                continue;
            }
            match view.acked.get(&key) {
                Some((acked_tick, _)) if *acked_tick >= tick => {}
                _ => {
                    view.acked.insert(key, (tick, bytes));
                }
            }
        }
    }
}

/// 이번 프레임의 복제 대상: `NetId` → (이름, [(컴포넌트, 바이트)]).
type Snapshot = BTreeMap<NetId, (Option<String>, Vec<(&'static str, Vec<u8>)>)>;

fn assign_ids(world: &mut World, server: &mut NetServer) {
    let fresh: Vec<Entity> = world
        .query_filtered::<Entity, (With<Replicated>, Without<NetId>)>()
        .collect();
    for entity in fresh {
        let id = NetId(server.next_id);
        server.next_id += 1;
        world.insert(entity, id);
        server.ids.insert(id, entity);
    }
    let gone: Vec<NetId> = server
        .ids
        .iter()
        .filter(|(_, e)| !world.contains(**e) || !world.has::<Replicated>(**e))
        .map(|(id, _)| *id)
        .collect();
    for id in gone {
        if let Some(entity) = server.ids.remove(&id)
            && world.contains(entity)
        {
            world.remove::<NetId>(entity);
        }
    }
}

fn snapshot(
    world: &World,
    server: &NetServer,
    registry: &TypeRegistry,
    rules: &ReplicationRules,
    dict: &Dictionary,
) -> Snapshot {
    server
        .ids
        .iter()
        .map(|(id, entity)| {
            let name = world.get::<Name>(*entity).map(|n| n.as_str().to_owned());
            let components = registry
                .iter()
                .filter(|r| !rules.excluded.contains(r.name()))
                .filter_map(|r| {
                    r.value_of(world, *entity)
                        .map(|v| (r.name(), value_bytes(&v, dict)))
                })
                .collect();
            (*id, (name, components))
        })
        .collect()
}

/// `Stage::Last`: 복제 상태를 계산해 보낸다.
pub(crate) fn server_send(world: &mut World) {
    let Some(mut server) = world.remove_resource::<NetServer>() else {
        return;
    };
    let Some(registry) = world.remove_resource::<TypeRegistry>() else {
        world.insert_resource(server);
        return;
    };
    let rules = world
        .remove_resource::<ReplicationRules>()
        .unwrap_or_default();
    let dict = server.dict.take().unwrap_or_else(|| dictionary(&registry));
    assign_ids(world, &mut server);
    let current = snapshot(world, &server, &registry, &rules, &dict);
    server.tick += 1;
    let tick = server.tick;
    let mut stats = server.stats;
    for (client_id, view) in &mut server.clients {
        let (updates, mutations) =
            diff_for_client(view, *client_id, &current, &dict, tick, &mut stats);
        if let Some(updates) = updates {
            server
                .endpoint
                .renet
                .send_message(*client_id, ServerChannel::Updates, updates);
        }
        for chunk in mutations {
            server
                .endpoint
                .renet
                .send_message(*client_id, ServerChannel::Mutations, chunk);
        }
    }
    server.stats = stats;
    server.endpoint.flush();
    server.dict = Some(dict);
    world.insert_resource(rules);
    world.insert_resource(registry);
    world.insert_resource(server);
}

/// 한 클라이언트에 보낼 (Updates 메시지, Mutations 조각들).
fn diff_for_client(
    view: &mut ClientView,
    client_id: ClientId,
    current: &Snapshot,
    dict: &Dictionary,
    tick: u64,
    stats: &mut ServerStats,
) -> (Option<Vec<u8>>, Vec<Vec<u8>>) {
    let mut updates = UpdateWriter::default();
    if !view.welcomed {
        updates.welcome(dict.hash(), client_id);
        view.welcomed = true;
    }
    // 사라진 엔티티
    let gone: Vec<NetId> = view
        .spawned
        .keys()
        .filter(|id| !current.contains_key(id))
        .copied()
        .collect();
    for id in gone {
        updates.despawn(id);
        if let Some(components) = view.spawned.remove(&id) {
            for component in components {
                view.acked.remove(&(id, component));
                view.inserted_in.remove(&(id, component));
            }
        }
    }
    let mut changed: Vec<(Key, &[u8])> = Vec::new();
    for (id, (name, components)) in current {
        let known = view.spawned.entry(*id).or_insert_with(|| {
            updates.spawn(*id, name.as_deref());
            BTreeSet::new()
        });
        let present: BTreeSet<&'static str> = components.iter().map(|(c, _)| *c).collect();
        for removed in known.difference(&present).copied().collect::<Vec<_>>() {
            updates.remove(dict, *id, removed);
            known.remove(removed);
            view.acked.remove(&(*id, removed));
            view.inserted_in.remove(&(*id, removed));
        }
        for (component, bytes) in components {
            let key = (*id, *component);
            if known.insert(component) {
                updates.insert(dict, *id, component, bytes);
                view.acked.insert(key, (tick, bytes.clone()));
                view.inserted_in.insert(key, view.updates_sent + 1);
            } else if view.acked.get(&key).is_none_or(|(_, b)| b != bytes) {
                changed.push((key, bytes));
            }
        }
    }
    let updates = (!updates.is_empty()).then(|| {
        view.updates_sent += 1;
        stats.updates += 1;
        updates.finish(tick)
    });
    let mut writer = MutationWriter::new(tick, view.processed);
    let mut sent: BTreeMap<u32, Vec<(Key, Vec<u8>)>> = BTreeMap::new();
    // 확인 전에 같은 값을 또 보내는 것 (지연 동안 값이 멈춰 있으면 생긴다) — 손실 대비 비용
    let mut in_flight: HashMap<Key, &[u8]> = HashMap::new();
    for (key, bytes) in view.pending.values().flatten() {
        in_flight.insert(*key, bytes);
    }
    for (key, bytes) in changed {
        let requires = view.inserted_in.get(&key).copied().unwrap_or(0);
        let chunk = writer.push(dict, key.0, key.1, bytes, requires);
        if in_flight.get(&key).is_some_and(|b| *b == bytes) {
            stats.resent += 1;
        }
        sent.entry(chunk).or_default().push((key, bytes.to_vec()));
        stats.mutations += 1;
    }
    for (chunk, entries) in sent {
        view.pending.insert((tick, chunk), entries);
    }
    view.pending = view
        .pending
        .split_off(&(tick.saturating_sub(PENDING_TICKS), 0));
    (updates, writer.finish())
}
