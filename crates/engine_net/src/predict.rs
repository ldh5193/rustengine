//! 클라이언트 예측과 보정 (UE `CharacterMovementComponent`의 saved moves + `ClientAdjustPosition`).
//!
//! ```text
//! 클라이언트                                   서버
//! 입력 n  ── 바로 내 캐릭터에 적용, (n, 결과) 기록 ──►  입력을 받은 순서대로 하나씩 적용 (take_inputs)
//!                                              ◄──  값 + "입력 k까지 처리함"(input_ack)
//! 기록의 k번 결과 == 서버 값?  같으면 그대로 (지연이 있어도 입력 즉시 반응)
//!                              다르면 서버 값에서 시작해 k+1..n 입력을 다시 적용 (보정)
//! ```
//!
//! 게임은 이동 한 번을 계산하는 **같은 함수**를 서버와 클라이언트가 함께 쓴다 (`step`). 같은 입력·같은 시작 값이면
//! 같은 결과(f64, 결정적) → 손실·지연이 있어도 보정이 일어나지 않는다. 서버만 아는 일(밀려남, 순간이동)이 있으면 보정된다.
//!
//! 월드 전체 되감기(M7 `capture_state`)는 쓰지 않는다: 예측 대상이 물리 강체가 아니고, 다른 엔티티는 서버 값을 보간한다.
//! 강체를 예측해야 하는 게임이 생기면 그때 되감기 방식을 더한다.

use std::collections::VecDeque;
use std::sync::Arc;

use engine_app::{App, Stage};
use engine_ecs::{Entity, World};
use engine_reflect::{Reflect, Value};
use engine_transform::Transform;

use crate::{NetClient, Owner, Predicted};

/// 아직 서버 확인을 받지 못한 입력을 이만큼까지 기억한다 (2초).
const MAX_MOVES: usize = 120;

/// 같은 값으로 보는 오차 (월드 단위). 같은 함수·같은 입력이면 비트 단위로 같으므로 아주 작게.
const TOLERANCE: f64 = 1e-6;

/// 예측 상태 (클라이언트 리소스 안).
#[derive(Debug, Default)]
pub(crate) struct PredictionState {
    /// 서버가 처리한 마지막 입력 번호
    pub input_ack: u64,
    /// 지금 적용 중인 Mutations 조각의 `input_ack`
    pub applying_ack: u64,
    /// 확인 전 입력: (번호, dt, 값)
    moves: VecDeque<(u64, f32, Value)>,
    /// 마지막으로 내 캐릭터에 적용한 입력 번호
    predicted: u64,
    /// 예측을 시작한 입력 번호 (이 번호까지는 예측하지 않았다 → 그 서버 값은 보정이 아니라 맞추기)
    started: u64,
    /// 입력 번호별 예측 결과
    history: VecDeque<(u64, Transform)>,
    /// 이번 프레임에 받은 내 캐릭터의 서버 값: (틱, 처리한 입력 번호, 값)
    server: Option<(u64, u64, Transform)>,
    /// 예측 대상
    entity: Option<Entity>,
    /// 마지막으로 비교한 서버 확인 번호 (같은 번호의 값이 다시 와도 같은 기록과 비교)
    compared: u64,
    /// 보정 횟수
    pub corrections: u64,
    /// 마지막 보정의 크기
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

/// 게임의 이동 함수 (입력 타입을 지운 것).
#[derive(Clone)]
struct Predictor(StepFn);

/// 예측 등록 확장.
pub trait PredictionAppExt {
    /// 클라이언트에서 내 캐릭터(`Owner`가 나)를 입력 즉시 `step`으로 움직이고, 서버 값과 어긋나면 고친다.
    /// 서버도 [`NetServer::take_inputs`](crate::NetServer::take_inputs)로 꺼낸 입력마다 **같은 `step`**을 불러야 한다.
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

/// 내 캐릭터를 찾아 `Predicted`를 붙인다 (`client_receive` 끝에서).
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
        // 새 캐릭터 (처음, 또는 다시 시작): 지난 기록은 버리고 지금부터 예측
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

/// `Stage::Update` (게임이 `set_input`한 뒤): 서버 값과 비교해 보정하고, 새 입력을 적용한다.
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
        return; // 늦게 온 옛 값
    }
    state.compared = ack;
    // 서버가 처리한 입력 이전 기록은 이제 필요 없다. ack번 결과는 남겨 둔다 —
    // 서버는 클라이언트가 값을 확인할 때까지 같은 값(같은 ack)을 다시 보낼 수 있다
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
    // 예측을 시작하기 전 입력까지의 서버 값: 비교할 기록이 없다 → 틀린 예측이 아니라 처음 맞추기 (보정으로 세지 않는다)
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
    // 서버 값에서 시작해 확인 안 된 입력을 다시 적용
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
