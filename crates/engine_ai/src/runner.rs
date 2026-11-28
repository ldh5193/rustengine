//! 트리 실행기: 엔티티마다 실행 상태를 두고 고정 틱마다 한 번 돌린다.
//!
//! 실행 의미 (UE `BehaviorTree`와 같은 **메모리형**):
//! - Sequence/Selector는 실행 중인 자식을 기억했다가 다음 틱에 거기서 이어 간다 (끝난 자식을 다시 돌리지 않음).
//! - 데코레이터 abort가 반응성을 준다:
//!   - `Itself`: 이 가지가 실행 중인데 조건이 거짓이 되면 가지를 중단하고 실패.
//!   - `LowerPriority`: Selector의 더 오른쪽(낮은 우선순위) 자식이 실행 중인데 이 조건이 참이 되면 그것을 중단하고 이 가지로.
//! - 루트의 자식이 끝나면(성공·실패) 다음 틱에 처음부터 다시 (UE와 같이 반복).
//!
//! UE와 다른 점: 데코레이터가 노드에 "붙는" 대신 자식 하나짜리 노드다. 조건 검사는 매 틱 (UE는 블랙보드 변경 알림)이지만,
//! `LowerPriority`는 UE 옵저버처럼 마지막으로 본 값이 거짓 → 참으로 바뀔 때만 중단한다.

use std::collections::VecDeque;
use std::sync::Arc;

use engine_ecs::{Component, Entity, World};

use crate::Blackboard;
use crate::nodes::{BtAction, BtContext, Status};
use crate::tree::{CNode, CompiledTree, Condition};

/// 노드의 마지막 결과 (디버거 색).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeResult {
    /// 성공.
    Success,
    /// 실패.
    Failure,
    /// 진행 중.
    Running,
    /// 중단됨 (abort).
    Aborted,
}

impl NodeResult {
    /// 이름 (`success` ..).
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::Failure => "failure",
            Self::Running => "running",
            Self::Aborted => "aborted",
        }
    }
}

impl From<Status> for NodeResult {
    fn from(s: Status) -> Self {
        match s {
            Status::Success => Self::Success,
            Status::Failure => Self::Failure,
            Status::Running => Self::Running,
        }
    }
}

/// 실행 중인 잎이 바뀐 기록 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transition {
    /// 트리 틱 번호.
    pub tick: u64,
    /// 이전 잎 노드 ID (없으면 빈 문자열).
    pub from: String,
    /// 새 잎 노드 ID (없으면 빈 문자열).
    pub to: String,
}

#[derive(Debug, Clone, Copy, Default)]
struct NodeState {
    running: bool,
    /// 복합 노드: 실행 중인 자식 위치.
    cursor: usize,
    /// 쿨다운이 풀리는 트리 시각.
    until: f64,
    /// 데코레이터: 마지막으로 본 조건 값 (`LowerPriority` abort는 거짓 → 참으로 바뀔 때만).
    observed: Option<bool>,
}

/// 남겨 둘 전이 기록 수.
const HISTORY: usize = 32;

/// 엔티티의 트리 실행 상태 (`BehaviorTree`가 붙으면 자동으로 붙는다). 저장되지 않는다.
#[derive(Component, Default)]
pub struct BtRunner {
    pub(crate) tree: Option<Arc<CompiledTree>>,
    state: Vec<NodeState>,
    actions: Vec<Option<Box<dyn BtAction>>>,
    pub(crate) last: Vec<Option<NodeResult>>,
    /// 이번 틱 끝에 실행 중인 경로 (루트 → 잎).
    pub(crate) active: Vec<usize>,
    pub(crate) history: VecDeque<Transition>,
    /// 트리 틱 수 (이 엔티티 기준).
    pub(crate) ticks: u64,
    /// 트리 시각 (초).
    time: f64,
}

impl BtRunner {
    /// 지금 돌리는 트리.
    #[must_use]
    pub fn tree(&self) -> Option<&Arc<CompiledTree>> {
        self.tree.as_ref()
    }

    /// 실행 중인 경로의 노드 ID들 (루트 → 잎).
    #[must_use]
    pub fn active_path(&self) -> Vec<&str> {
        let Some(tree) = &self.tree else {
            return Vec::new();
        };
        self.active.iter().map(|i| tree.ids[*i].as_str()).collect()
    }

    /// 실행 중인 잎 노드 ID.
    #[must_use]
    pub fn active_leaf(&self) -> Option<&str> {
        self.active_path().last().copied()
    }

    /// 노드의 마지막 결과.
    #[must_use]
    pub fn last_result(&self, id: &str) -> Option<NodeResult> {
        let tree = self.tree.as_ref()?;
        self.last.get(tree.index_of(id)?).copied().flatten()
    }

    /// 실행 중인 잎이 바뀐 기록 (오래된 것부터).
    pub fn history(&self) -> impl Iterator<Item = &Transition> {
        self.history.iter()
    }

    /// 트리 틱 수.
    #[must_use]
    pub fn ticks(&self) -> u64 {
        self.ticks
    }

    /// 새 트리로 바꾼다 (실행 중인 액션은 중단). 블랙보드는 그대로.
    pub(crate) fn set_tree(
        &mut self,
        tree: Arc<CompiledTree>,
        world: &mut World,
        entity: Entity,
        blackboard: &mut Blackboard,
        dt: f64,
    ) {
        self.abort_all(world, entity, blackboard, dt);
        let n = tree.len();
        self.state = vec![NodeState::default(); n];
        self.actions = (0..n).map(|_| None).collect();
        self.last = vec![None; n];
        self.active.clear();
        self.tree = Some(tree);
    }

    fn abort_all(
        &mut self,
        world: &mut World,
        entity: Entity,
        blackboard: &mut Blackboard,
        dt: f64,
    ) {
        let Some(tree) = self.tree.clone() else {
            return;
        };
        let mut exec = Exec {
            tree: &tree,
            run: self,
            world,
            entity,
            blackboard,
            dt,
        };
        exec.abort(0);
    }

    /// 한 틱 돌린다.
    pub(crate) fn tick(
        &mut self,
        world: &mut World,
        entity: Entity,
        blackboard: &mut Blackboard,
        dt: f64,
    ) {
        let Some(tree) = self.tree.clone() else {
            return;
        };
        self.ticks += 1;
        self.time += dt;
        let before = self.active.last().copied();
        {
            let mut exec = Exec {
                tree: &tree,
                run: self,
                world,
                entity,
                blackboard,
                dt,
            };
            exec.tick(0);
        }
        // 실행 중 경로
        self.active.clear();
        let mut at = 0;
        while self.state.get(at).is_some_and(|s| s.running) {
            self.active.push(at);
            let next = match &tree.nodes[at] {
                CNode::Selector(c) | CNode::Sequence(c) => c.get(self.state[at].cursor).copied(),
                CNode::Task(_) => None,
                other => other.children().first().copied(),
            };
            match next {
                Some(n) => at = n,
                None => break,
            }
        }
        let after = self.active.last().copied();
        if before != after {
            let id = |i: Option<usize>| i.map_or_else(String::new, |i| tree.ids[i].clone());
            if self.history.len() == HISTORY {
                self.history.pop_front();
            }
            self.history.push_back(Transition {
                tick: self.ticks,
                from: id(before),
                to: id(after),
            });
        }
    }
}

struct Exec<'a> {
    tree: &'a CompiledTree,
    run: &'a mut BtRunner,
    world: &'a mut World,
    entity: Entity,
    blackboard: &'a mut Blackboard,
    dt: f64,
}

impl Exec<'_> {
    fn condition(&self, cond: &Condition) -> bool {
        match cond {
            Condition::IsSet { key, negate } => self.blackboard.is_set(key) != *negate,
            Condition::Compare { key, op, value } => self
                .blackboard
                .float_named(key)
                .is_some_and(|v| op.test(v, *value)),
            Condition::Bool { key, value } => {
                matches!(self.blackboard.get(key), Some(crate::BbValue::Bool(b)) if b == value)
            }
        }
    }

    fn tick(&mut self, i: usize) -> Status {
        let tree = self.tree;
        let running = self.run.state[i].running;
        let status = match &tree.nodes[i] {
            CNode::Root { child } => self.tick(*child),
            CNode::Sequence(children) => self.composite(i, children, Status::Success),
            CNode::Selector(children) => {
                self.lower_priority_aborts(i, children);
                self.composite(i, children, Status::Failure)
            }
            CNode::Decorator { cond, abort, child } => {
                let pass = self.condition(cond);
                self.run.state[i].observed = Some(pass);
                if running && abort.itself() && !pass {
                    self.abort(*child);
                    Status::Failure
                } else if !running && !pass {
                    Status::Failure
                } else {
                    self.tick(*child)
                }
            }
            CNode::Cooldown { seconds, child } => {
                if !running && self.run.time + 1e-9 < self.run.state[i].until {
                    Status::Failure
                } else {
                    let s = self.tick(*child);
                    if s != Status::Running {
                        self.run.state[i].until = self.run.time + seconds;
                    }
                    s
                }
            }
            CNode::Task(proto) => {
                if !running || self.run.actions[i].is_none() {
                    self.run.actions[i] = Some(proto.instantiate());
                }
                let mut ctx = BtContext {
                    world: self.world,
                    entity: self.entity,
                    blackboard: self.blackboard,
                    dt: self.dt,
                };
                let s = self.run.actions[i]
                    .as_mut()
                    .map_or(Status::Failure, |a| a.tick(&mut ctx));
                if s != Status::Running {
                    self.run.actions[i] = None;
                }
                s
            }
        };
        self.run.state[i].running = status == Status::Running;
        self.run.last[i] = Some(status.into());
        status
    }

    /// Sequence(`go_on` = Success) / Selector(`go_on` = Failure).
    fn composite(&mut self, i: usize, children: &[usize], go_on: Status) -> Status {
        let start = if self.run.state[i].running {
            self.run.state[i].cursor
        } else {
            0
        };
        for (slot, &child) in children.iter().enumerate().skip(start) {
            let s = self.tick(child);
            if s == Status::Running {
                self.run.state[i].cursor = slot;
                return Status::Running;
            }
            if s != go_on {
                self.run.state[i].cursor = 0;
                return s;
            }
        }
        self.run.state[i].cursor = 0;
        go_on
    }

    /// Selector가 오른쪽 자식을 실행 중일 때, 왼쪽(우선순위 높은) 자식 데코레이터 중 `LowerPriority` 조건이
    /// 참이 **된**(지난번에 본 값이 거짓) 것이 있으면 전환. UE 옵저버처럼 값이 바뀔 때만 반응한다:
    /// 조건이 참인 채로 그 가지가 실패했다면 낮은 가지를 매 틱 다시 시작하지 않는다.
    fn lower_priority_aborts(&mut self, i: usize, children: &[usize]) {
        if !self.run.state[i].running {
            return;
        }
        let cursor = self.run.state[i].cursor;
        let tree = self.tree;
        for (slot, &child) in children.iter().enumerate().take(cursor) {
            let CNode::Decorator { cond, abort, .. } = &tree.nodes[child] else {
                continue;
            };
            if !abort.lower() {
                continue;
            }
            let pass = self.condition(cond);
            let before = self.run.state[child].observed.replace(pass);
            if pass && before != Some(true) {
                if let Some(&current) = children.get(cursor) {
                    self.abort(current);
                }
                self.run.state[i].cursor = slot;
                return;
            }
        }
    }

    /// 실행 중인 가지를 중단한다 (잎 액션의 `abort` 호출).
    fn abort(&mut self, i: usize) {
        if !self.run.state[i].running {
            return;
        }
        let tree = self.tree;
        match &tree.nodes[i] {
            CNode::Task(_) => {
                if let Some(mut action) = self.run.actions[i].take() {
                    let mut ctx = BtContext {
                        world: self.world,
                        entity: self.entity,
                        blackboard: self.blackboard,
                        dt: self.dt,
                    };
                    action.abort(&mut ctx);
                }
            }
            CNode::Selector(c) | CNode::Sequence(c) => {
                if let Some(&child) = c.get(self.run.state[i].cursor) {
                    self.abort(child);
                }
                self.run.state[i].cursor = 0;
            }
            other => {
                for child in other.children() {
                    self.abort(child);
                }
            }
        }
        self.run.state[i].running = false;
        self.run.last[i] = Some(NodeResult::Aborted);
    }
}
