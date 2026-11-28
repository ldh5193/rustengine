//! 클라이언트 쪽 복제: 서버 메시지를 월드에 적용한다 (UE: 클라이언트의 복제된 액터 — 권한 없음, 받은 값만 반영).
//!
//! - Updates(신뢰·순서)는 받은 순서대로 바로 적용한다.
//! - Mutations(비신뢰)는 머리말의 `updates`만큼 Updates를 적용한 뒤에 적용한다 (스폰보다 값이 먼저 온 경우 보류).
//!   컴포넌트마다 마지막으로 적용한 틱보다 **새로운** 값만 쓴다 (늦게 도착한 옛 값 무시).
//! - Mutations 조각은 **적용(또는 옛 값이라 버림)한 뒤에** 확인(ack)을 서버로 보낸다. 보류했다가 버린 조각은
//!   확인하지 않는다 → 서버가 그 값을 다시 보낸다.
//! - 게임이 [`NetClient::set_input`]으로 넣은 입력을 최근 [`INPUT_REDUNDANCY`]개씩 겹쳐 보낸다 (UE `ServerMove`).
//! - 원격 엔티티의 `Transform`은 **보간**한다 (UE SimulatedProxy): 받은 값을 (서버 틱, 값)으로 쌓고,
//!   `최근 서버 틱 - interpolation_delay` 시점의 값을 앞뒤 두 샘플 사이에서 계산해 쓴다.
//!   지연·지터·손실로 도착이 들쭉날쭉해도 움직임이 일정하다 (대가: 100ms 과거를 본다).

use std::collections::{BTreeMap, HashMap, VecDeque};

use engine_ecs::{Entity, Name, World};
use engine_reflect::{Reflect, Value};
use engine_scene::TypeRegistry;
use engine_transform::Transform;

use crate::codec::{Dictionary, fits_depth};
use crate::protocol::{
    MutationHeader, MutationValues, Op, read_mutations, read_updates, value_bytes, write_acks,
    write_inputs,
};
use crate::server::dictionary;
use crate::{ClientChannel, ClientEndpoint, NetId, Predicted, Replicated, ServerChannel};

/// 보류할 수 있는 Mutations 조각 수 (넘으면 오래된 것부터 버린다).
const MAX_BUFFERED: usize = 256;

/// 입력을 몇 개씩 겹쳐 보내는지 (연속 손실 대비).
pub const INPUT_REDUNDANCY: usize = 8;

/// 서버 틱 속도 (헤드리스·고정 틱과 같은 60Hz).
const TICK_RATE: f64 = 60.0;

/// 엔티티당 보간 샘플 수 상한.
const MAX_SAMPLES: usize = 64;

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
    client_id: Option<u64>,
    /// 최근 입력 (최신부터): (번호, dt, 값) — 겹쳐 보내기용
    inputs: VecDeque<(u64, f32, Value)>,
    input_seq: u64,
    /// 예측: 서버가 처리한 마지막 입력 번호, 아직 확인 안 된 입력, 예측 결과, 보정
    pub(crate) prediction: crate::predict::PredictionState,
    samples: BTreeMap<NetId, VecDeque<(u64, Transform)>>,
    render_tick: f64,
    /// 보간 지연 (서버 틱). 기본 6 = 100ms. 0이면 보간하지 않고 받은 값을 그대로 쓴다
    pub interpolation_delay: f64,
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
            client_id: None,
            inputs: VecDeque::new(),
            input_seq: 0,
            prediction: crate::predict::PredictionState::default(),
            samples: BTreeMap::new(),
            render_tick: 0.0,
            interpolation_delay: 6.0,
            mismatch: false,
            stats: ClientStats::default(),
        }
    }

    /// 서버가 이 클라이언트를 부르는 번호 (환영 메시지를 받은 뒤). `Owner::client`와 같으면 내 것.
    #[must_use]
    pub fn client_id(&self) -> Option<u64> {
        self.client_id
    }

    /// 이번 프레임 입력과 그 프레임 시간(초). 프레임 끝에 최근 입력들과 함께 서버로 간다.
    /// 예측([`PredictionAppExt::predict`](crate::PredictionAppExt::predict))을 켰으면 내 캐릭터에 바로 적용된다.
    /// 서버가 읽지 못할 만큼 깊게 중첩된 입력([`MAX_DEPTH`](crate::codec::MAX_DEPTH) 초과)은 버린다.
    pub fn set_input(&mut self, input: &impl Reflect, dt: f32) {
        let value = input.to_value();
        if !fits_depth(&value) {
            tracing::debug!("입력이 너무 깊게 중첩돼 보내지 않습니다");
            return;
        }
        self.input_seq += 1;
        self.inputs.push_front((self.input_seq, dt, value.clone()));
        self.inputs.truncate(INPUT_REDUNDANCY);
        self.prediction.push_move(self.input_seq, dt, value);
    }

    /// 서버가 처리했다고 알려 온 마지막 입력 번호.
    #[must_use]
    pub fn input_ack(&self) -> u64 {
        self.prediction.input_ack
    }

    /// 예측이 서버와 달라 고친 횟수 (UE `ClientAdjustPosition`).
    #[must_use]
    pub fn corrections(&self) -> u64 {
        self.prediction.corrections
    }

    /// 보간이 보여 주는 서버 시점 (틱).
    #[must_use]
    pub fn render_tick(&self) -> f64 {
        self.render_tick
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
                // 받은 메시지 수는 센다: Mutations 머리말의 `updates`가 이 수를 기준으로 한다 (안 세면 그 뒤 값이 영영 보류)
                client.updates_applied += 1;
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
                client.server_tick = client.server_tick.max(header.tick);
                client.prediction.input_ack = client.prediction.input_ack.max(header.input_ack);
                if header.updates > client.updates_applied {
                    client.stats.buffered += 1;
                    client.buffered.push((header, values));
                } else {
                    acks.push((header.tick, header.chunk));
                    if !client.mismatch {
                        client.prediction.applying_ack = header.input_ack;
                        apply_values(world, &registry, &mut client, header.tick, values);
                    }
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
    // 버린 조각은 확인하지 않았으므로 서버가 그 값을 다시 보낸다
    client.buffered.drain(..excess);
    let mut now = now;
    now.sort_by_key(|(h, _)| (h.tick, h.chunk));
    for (header, values) in now {
        acks.push((header.tick, header.chunk));
        if !client.mismatch {
            client.prediction.applying_ack = header.input_ack;
            apply_values(world, &registry, &mut client, header.tick, values);
        }
    }
    if !acks.is_empty() {
        client
            .endpoint
            .renet
            .send_message(ClientChannel::Input, write_acks(&acks));
    }
    interpolate(world, &mut client, dt.as_secs_f64());
    crate::predict::mark_predicted(world, &mut client);
    client.dict = Some(dict);
    world.insert_resource(registry);
    world.insert_resource(client);
}

/// `Stage::Last`: 쌓인 메시지를 보낸다.
pub(crate) fn client_send(world: &mut World) {
    let Some(client) = world.resource_mut::<NetClient>() else {
        return;
    };
    if let Some(dict) = &client.dict
        && !client.inputs.is_empty()
    {
        let encoded: Vec<(f32, Vec<u8>)> = client
            .inputs
            .iter()
            .map(|(_, dt, v)| (*dt, value_bytes(v, dict)))
            .collect();
        let refs: Vec<(f32, &[u8])> = encoded.iter().map(|(dt, b)| (*dt, b.as_slice())).collect();
        let latest = client.inputs.front().map_or(0, |(seq, _, _)| *seq);
        client
            .endpoint
            .renet
            .send_message(ClientChannel::Input, write_inputs(latest, &refs));
    }
    client.endpoint.flush();
}

/// 보간 시계를 진행하고 원격 엔티티의 `Transform`을 그 시점 값으로 쓴다.
fn interpolate(world: &mut World, client: &mut NetClient, dt: f64) {
    if client.interpolation_delay <= 0.0 || client.server_tick == 0 {
        return;
    }
    #[expect(clippy::cast_precision_loss, reason = "틱 수는 2^52보다 훨씬 작다")]
    let target = client.server_tick as f64 - client.interpolation_delay;
    client.render_tick += dt * TICK_RATE;
    let error = target - client.render_tick;
    if client.render_tick <= 0.0 || error.abs() > 30.0 {
        client.render_tick = target; // 처음이거나 크게 어긋나면 맞춘다
    } else {
        client.render_tick += error * 0.05; // 작게 어긋나면 천천히 (끊김 없이)
    }
    let t = client.render_tick;
    for (id, samples) in &mut client.samples {
        // 보간에 필요한 앞 샘플 하나만 남기고 지난 것은 버린다
        #[expect(clippy::cast_precision_loss, reason = "틱 수")]
        while samples.len() > 2 && samples.get(1).is_some_and(|(tick, _)| (*tick as f64) <= t) {
            samples.pop_front();
        }
        let Some(entity) = client.map.get(id).copied() else {
            continue;
        };
        if world.has::<Predicted>(entity) {
            continue;
        }
        let Some(value) = sample_at(samples, t) else {
            continue;
        };
        if let Some(transform) = world.get_mut::<Transform>(entity) {
            *transform = value;
        }
    }
}

/// 샘플들 사이에서 시점 `t`의 값 (앞뒤 밖이면 가장 가까운 끝 값, 외삽하지 않는다).
#[expect(clippy::cast_precision_loss, reason = "틱 수")]
fn sample_at(samples: &VecDeque<(u64, Transform)>, t: f64) -> Option<Transform> {
    let (first_tick, first) = samples.front()?;
    if t <= *first_tick as f64 {
        return Some(*first);
    }
    for pair in samples.iter().zip(samples.iter().skip(1)) {
        let ((ta, a), (tb, b)) = pair;
        let (ta, tb) = (*ta as f64, *tb as f64);
        if t <= tb {
            let s = (t - ta) / (tb - ta);
            #[expect(clippy::cast_possible_truncation, reason = "회전·크기는 f32")]
            let s32 = s as f32;
            return Some(Transform {
                translation: a.translation.lerp(b.translation, s),
                rotation: a.rotation.lerp(b.rotation, s32).normalize(),
                scale: a.scale.lerp(b.scale, s32),
            });
        }
    }
    samples.back().map(|(_, last)| *last)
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
        Op::Welcome {
            dict_hash,
            client_id,
        } => {
            client.client_id = Some(client_id);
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
            client.samples.remove(&id);
            client.applied.retain(|(n, _), _| *n != id);
        }
        Op::Insert {
            id,
            component,
            value,
        } => {
            if write(world, registry, client, id, &component, tick, &value) {
                client.applied.insert((id, component), tick);
            }
        }
        Op::Remove { id, component } => {
            if let (Some(entity), Some(registration)) =
                (client.map.get(&id), registry.get(&component))
            {
                registration.remove(world, *entity);
            }
            // 떼기 전에 보낸 옛 값이 늦게 와서 다시 붙이지 않도록 뗀 틱을 기록한다
            client.applied.insert((id, component), tick);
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
        if write(world, registry, client, id, &key.1, tick, &value) {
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
    tick: u64,
    value: &Value,
) -> bool {
    let (Some(entity), Some(registration)) = (client.map.get(&id), registry.get(component)) else {
        client.stats.errors += 1;
        return false;
    };
    let entity = *entity;
    let predicted = world.has::<Predicted>(entity);
    let before = if predicted && component == "Transform" {
        world.get::<Transform>(entity).copied()
    } else {
        None
    };
    match registration.insert(world, entity, value) {
        Ok(()) => {
            if let Some(before) = before
                && let Ok(server) = Transform::from_value(value)
            {
                // 내 캐릭터: 서버 값은 "그 입력까지의 결과"로만 쓰고, 화면에는 예측 값을 유지한다 (보정은 predict가)
                client.prediction.server_state(server, tick);
                if let Some(transform) = world.get_mut::<Transform>(entity) {
                    *transform = before;
                }
            } else if component == "Transform"
                && let Ok(transform) = Transform::from_value(value)
            {
                let samples = client.samples.entry(id).or_default();
                samples.push_back((tick, transform));
                if samples.len() > MAX_SAMPLES {
                    samples.pop_front();
                }
            }
            true
        }
        Err(error) => {
            client.stats.errors += 1;
            tracing::warn!(%id, component, %error, "복제 값을 쓸 수 없습니다");
            false
        }
    }
}
