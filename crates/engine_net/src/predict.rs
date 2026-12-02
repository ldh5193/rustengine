//! 클라이언트 예측과 보정: 입력을 바로 적용하고 서버 값과 어긋나면 다시 적용한다.

use std::collections::VecDeque;
use std::sync::Arc;

use engine_app::{App, Stage};
use engine_ecs::{Entity, World};
use engine_reflect::{Reflect, Value};
use engine_transform::Transform;

use crate::{NetClient, Owner, Predicted};

const MAX_MOVES: usize = 120;

const TOLERANCE: f64 = 1e-6;

#[derive(Debug, Default)]
pub(crate) struct PredictionState {
    pub input_ack: u64,
    /// 지금 적용 중인 Mutations 조각의 `input_ack`
    pub applying_ack: u64,
    moves: VecDeque<(u64, f32, Value)>,
    predicted: u64,
    /// 예측을 시작한 입력 번호 (이전 서버 값은 보정이 아니라 맞추기)
    started: u64,
    history: VecDeque<(u64, Transform)>,
    /// 이번 프레임에 받은 내 캐릭터의 서버 값: (틱, 처리한 입력 번호, 값)
    server: Option<(u64, u64, Transform)>,
    entity: Option<Entity>,
    compared: u64,
    pub corrections: u64,
    pub last_error: f64,
}

impl PredictionState {
    pub(crate) fn push_move(&mut self, seq: u64, dt: f32, value: Value) {
        self.moves.push_back((seq, dt, value));
        let excess = self.moves.len().saturating_sub(MAX_MOVES);
        self.moves.drain(..excess);
    }

    pub(crate) fn server_state(&mut self, transform: Transform, tick: u64) {
        if self.server.is_none_or(|(t, _, _)| tick >= t) {
            self.server = Some((tick, self.applying_ack, transform));
        }
    }
}

type StepFn = Arc<dyn Fn(&mut World, Entity, &Value, f32) + Send + Sync>;

#[derive(Clone)]
struct Predictor(StepFn);

/// 예측 등록 확장.
pub trait PredictionAppExt {
    /// 내 캐릭터를 입력 즉시 `step`으로 움직이고 서버 값과 어긋나면 고친다. 서버도 같은 `step`을 써야 한다.
    fn predict<I: Reflect>(&mut self, step: fn(&mut World, Entity, &I, f32)) -> &mut Self;
}

impl PredictionAppExt for App {
    fn predict<I: Reflect>(&mut self, step: fn(&mut World, Entity, &I, f32)) -> &mut Self {
        let erased: StepFn = Arc::new(move |world, entity, value, dt| {
            if let Ok(input) = I::from_value(value) {
                step(world, entity, &input, dt);
            }
        });
        self.insert_resource(Predictor(erased))
            .add_systems(Stage::Update, predict_system)
    }
}

pub(crate) fn mark_predicted(world: &mut World, client: &mut NetClient) {
    let Some(me) = client.client_id() else {
        return;
    };
    let mine = world
        .query::<(Entity, &Owner)>()
        .find(|(_, o)| o.client == me)
        .map(|(e, _)| e);
    let state = &mut client.prediction;
    if mine != state.entity {
        state.history.clear();
        state.predicted = state
            .moves
            .back()
            .map_or(state.predicted, |(seq, _, _)| *seq);
        state.started = state.predicted;
        state.server = None;
        state.entity = mine;
        if let Some(entity) = mine {
            world.insert(entity, Predicted);
        }
    }
}

fn predict_system(world: &mut World) {
    let Some(Predictor(step)) = world.resource::<Predictor>().cloned() else {
        return;
    };
    let Some(mut client) = world.remove_resource::<NetClient>() else {
        return;
    };
    let state = &mut client.prediction;
    if let Some(entity) = state.entity.filter(|e| world.contains(*e)) {
        reconcile(world, entity, state, &step);
        let fresh: Vec<(u64, f32, Value)> = state
            .moves
            .iter()
            .filter(|(seq, _, _)| *seq > state.predicted)
            .cloned()
            .collect();
        for (seq, dt, input) in fresh {
            step(world, entity, &input, dt);
            if let Some(t) = world.get::<Transform>(entity) {
                state.history.push_back((seq, *t));
            }
            state.predicted = seq;
        }
        let excess = state.history.len().saturating_sub(MAX_MOVES);
        state.history.drain(..excess);
    }
    world.insert_resource(client);
}

fn reconcile(world: &mut World, entity: Entity, state: &mut PredictionState, step: &StepFn) {
    let Some((_, ack, server)) = state.server.take() else {
        return;
    };
    if ack < state.compared {
        return;
    }
    state.compared = ack;
    // ack번 결과는 남긴다: 서버가 같은 ack의 값을 다시 보낼 수 있다
    let expected = state
        .history
        .iter()
        .find(|(seq, _)| *seq == ack)
        .map(|(_, t)| *t);
    state.history.retain(|(seq, _)| *seq >= ack);
    state.moves.retain(|(seq, _, _)| *seq > ack);
    let error = expected.map_or(f64::INFINITY, |e| {
        e.translation.distance(server.translation)
    });
    if error <= TOLERANCE {
        return;
    }
    let syncing = expected.is_none() && ack <= state.started;
    if !syncing {
        state.corrections += 1;
        state.last_error = if error.is_finite() { error } else { 0.0 };
        tracing::debug!(
            ack,
            error = state.last_error,
            replay = state.moves.len(),
            "예측 보정"
        );
    }
    if let Some(t) = world.get_mut::<Transform>(entity) {
        *t = server;
    }
    state.history.retain(|(seq, _)| *seq == ack);
    if state.history.is_empty() {
        state.history.push_back((ack, server));
    } else if let Some(first) = state.history.front_mut() {
        first.1 = server;
    }
    let replay: Vec<(u64, f32, Value)> = state
        .moves
        .iter()
        .filter(|(seq, _, _)| *seq <= state.predicted)
        .cloned()
        .collect();
    for (seq, dt, input) in replay {
        step(world, entity, &input, dt);
        if let Some(t) = world.get::<Transform>(entity) {
            state.history.push_back((seq, *t));
        }
    }
}
