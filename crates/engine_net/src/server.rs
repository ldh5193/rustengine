//! 서버 쪽 복제: 클라이언트가 확인한 값과 다른 것만 보낸다.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

use engine_ecs::{Entity, Name, With, Without, World};
use engine_reflect::{Reflect, Value};
use engine_scene::TypeRegistry;
use renet::{ClientId, ServerEvent};

use crate::codec::{Dictionary, fits_depth};
use crate::protocol::{
    ClientMessage, MutationWriter, UpdateWriter, read_client_message, value_bytes,
};
use crate::{
    ClientChannel, NetId, Owner, Replicated, ReplicationRules, ServerChannel, ServerEndpoint,
};

type Key = (NetId, &'static str);
type Entries = Vec<(Key, Vec<u8>)>;

/// 이 틱 수가 지나도록 확인이 안 온 값은 클라이언트에 있는지 모르므로 다시 보낸다.
const PENDING_TICKS: u64 = 120;

const PREDICTED_COMPONENT: &str = "Transform";

#[derive(Debug, Default)]
struct ClientView {
    welcomed: bool,
    spawned: BTreeMap<NetId, BTreeSet<&'static str>>,
    /// 클라이언트가 가진 것으로 확인된 값 (틱, 바이트)
    acked: HashMap<Key, (u64, Vec<u8>)>,
    /// 보냈지만 확인 전인 Mutations 조각: (틱, 조각) → 값들
    pending: BTreeMap<(u64, u32), Entries>,
    updates_sent: u64,
    input: Option<(u64, Value)>,
    queue: VecDeque<(u64, f32, Value)>,
    processed: u64,
    /// 컴포넌트를 넣은 Updates 메시지 번호
    inserted_in: HashMap<Key, u64>,
}

/// 서버 리소스: 끝점 + 복제 상태.
#[derive(Debug)]
pub struct NetServer {
    /// 끝점 (renet 통계는 `endpoint.renet`)
    pub endpoint: ServerEndpoint,
    dict: Option<Dictionary>,
    tick: u64,
    next_id: u32,
    ids: BTreeMap<NetId, Entity>,
    clients: BTreeMap<ClientId, ClientView>,
    too_deep: BTreeSet<&'static str>,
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
    /// 확인 전에 같은 값을 다시 보낸 수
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
            too_deep: BTreeSet::new(),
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

    /// 아직 처리하지 않은 입력을 순서대로 모두 꺼낸다: (번호, 프레임 시간, 값). 예측하는 이동은 이것으로.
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

struct Item {
    name: Option<String>,
    owner: Option<ClientId>,
    components: Vec<(&'static str, Vec<u8>)>,
}

type Snapshot = BTreeMap<NetId, Item>;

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
    server: &mut NetServer,
    registry: &TypeRegistry,
    rules: &ReplicationRules,
    dict: &Dictionary,
) -> Snapshot {
    let too_deep = &mut server.too_deep;
    server
        .ids
        .iter()
        .map(|(id, entity)| {
            let name = world.get::<Name>(*entity).map(|n| n.as_str().to_owned());
            let owner = world.get::<Owner>(*entity).map(|o| o.client);
            let components = registry
                .iter()
                .filter(|r| !rules.excluded.contains(r.name()))
                .filter_map(|r| {
                    let value = r.value_of(world, *entity)?;
                    if !fits_depth(&value) {
                        if too_deep.insert(r.name()) {
                            tracing::warn!(
                                component = r.name(),
                                max = crate::codec::MAX_DEPTH,
                                "값이 너무 깊게 중첩돼 복제하지 않습니다"
                            );
                        }
                        return None;
                    }
                    Some((r.name(), value_bytes(&value, dict)))
                })
                .collect();
            (
                *id,
                Item {
                    name,
                    owner,
                    components,
                },
            )
        })
        .collect()
}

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
    let current = snapshot(world, &mut server, &registry, &rules, &dict);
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

/// (키, 보낼 바이트, 비교용 바이트).
type Changed<'a> = (Key, &'a [u8], Cow<'a, [u8]>);

/// 예측 컴포넌트 비교용 바이트: 값 + 처리한 입력 번호 (입력을 처리하면 값이 같아도 다시 보낸다).
fn tracked_with_input(bytes: &[u8], processed: u64) -> Vec<u8> {
    let mut tracked = Vec::with_capacity(bytes.len() + 8);
    tracked.extend_from_slice(bytes);
    tracked.extend_from_slice(&processed.to_le_bytes());
    tracked
}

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
    let mut in_flight: HashMap<Key, Vec<(u64, &[u8])>> = HashMap::new();
    for (&(sent_tick, _), entries) in &view.pending {
        for (key, bytes) in entries {
            in_flight.entry(*key).or_default().push((sent_tick, bytes));
        }
    }
    let mut changed: Vec<Changed<'_>> = Vec::new();
    let mut resent = 0;
    for (id, item) in current {
        let known = view.spawned.entry(*id).or_insert_with(|| {
            updates.spawn(*id, item.name.as_deref());
            BTreeSet::new()
        });
        let present: BTreeSet<&'static str> = item.components.iter().map(|(c, _)| *c).collect();
        for removed in known.difference(&present).copied().collect::<Vec<_>>() {
            updates.remove(dict, *id, removed);
            known.remove(removed);
            view.acked.remove(&(*id, removed));
            view.inserted_in.remove(&(*id, removed));
        }
        let mine = item.owner == Some(client_id);
        for (component, bytes) in &item.components {
            let key = (*id, *component);
            let tracked: Cow<'_, [u8]> = if mine && *component == PREDICTED_COMPONENT {
                Cow::Owned(tracked_with_input(bytes, view.processed))
            } else {
                Cow::Borrowed(bytes)
            };
            if known.insert(component) {
                updates.insert(dict, *id, component, bytes);
                view.acked.insert(key, (tick, tracked.into_owned()));
                view.inserted_in.insert(key, view.updates_sent + 1);
                continue;
            }
            let acked = view.acked.get(&key);
            let acked_tick = acked.map(|(t, _)| *t);
            let unconfirmed = in_flight.get(&key);
            // 확인된 값과 같아도, 확인 뒤에 보낸 다른 값이 클라이언트에 있을 수 있으면 보낸다
            let differs = acked.is_none_or(|(_, b)| b.as_slice() != &*tracked)
                || unconfirmed.is_some_and(|sent| {
                    sent.iter()
                        .any(|(t, b)| Some(*t) > acked_tick && *b != &*tracked)
                });
            if differs {
                if unconfirmed.is_some_and(|sent| sent.iter().any(|(_, b)| *b == &*tracked)) {
                    resent += 1;
                }
                changed.push((key, bytes, tracked));
            }
        }
    }
    stats.resent += resent;
    let updates = (!updates.is_empty()).then(|| {
        view.updates_sent += 1;
        stats.updates += 1;
        updates.finish(tick)
    });
    let mut writer = MutationWriter::new(tick, view.processed);
    let mut sent: BTreeMap<u32, Vec<(Key, Vec<u8>)>> = BTreeMap::new();
    for (key, bytes, tracked) in changed {
        let requires = view.inserted_in.get(&key).copied().unwrap_or(0);
        let chunk = writer.push(dict, key.0, key.1, bytes, requires);
        sent.entry(chunk)
            .or_default()
            .push((key, tracked.into_owned()));
        stats.mutations += 1;
    }
    for (chunk, entries) in sent {
        view.pending.insert((tick, chunk), entries);
    }
    expire_pending(view, tick);
    (updates, writer.finish())
}

fn expire_pending(view: &mut ClientView, tick: u64) {
    let kept = view
        .pending
        .split_off(&(tick.saturating_sub(PENDING_TICKS), 0));
    let expired = std::mem::replace(&mut view.pending, kept);
    for ((sent_tick, _), entries) in expired {
        for (key, _) in entries {
            if view.acked.get(&key).is_some_and(|(t, _)| *t < sent_tick) {
                view.acked.remove(&key);
            }
        }
    }
}
