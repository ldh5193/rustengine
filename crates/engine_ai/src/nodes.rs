//! 비헤이비어 트리 노드 종류: 기본 제공 복합·데코레이터·태스크와 액션 트레이트.

use engine_ecs::{Entity, World};
use engine_graph::{
    DomainSpec, KeyAny, KeyBool, KeyEntity, KeyFloat, KeyVec2, NodeSpec, PinSpec, var_types,
};
use engine_reflect::Reflect;
use engine_transform::Transform;
use glam::DVec2;

use crate::Blackboard;

/// 도메인 이름.
pub const DOMAIN: &str = "behavior_tree";
/// 파일 이름 끝.
pub const EXTENSION: &str = ".bt.ron";
/// 흐름 핀 타입.
pub const FLOW: &str = "flow";

/// 노드 실행 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// 성공.
    Success,
    /// 실패.
    Failure,
    /// 아직 진행 중 (다음 틱에 이어서).
    Running,
}

/// 액션(태스크)이 받는 실행 문맥.
pub struct BtContext<'a> {
    /// 월드 (다른 엔티티·리소스 읽기·쓰기).
    pub world: &'a mut World,
    /// 이 트리를 돌리는 엔티티.
    pub entity: Entity,
    /// 이 엔티티의 블랙보드.
    pub blackboard: &'a mut Blackboard,
    /// 틱 간격 (초).
    pub dt: f64,
}

impl BtContext<'_> {
    /// 이 엔티티의 2D 위치.
    #[must_use]
    pub fn position(&self) -> Option<DVec2> {
        self.world
            .get::<Transform>(self.entity)
            .map(|t| t.translation.truncate())
    }

    /// 다른 엔티티의 2D 위치.
    #[must_use]
    pub fn position_of(&self, entity: Entity) -> Option<DVec2> {
        self.world
            .get::<Transform>(entity)
            .map(|t| t.translation.truncate())
    }

    /// 이 엔티티를 `target` 쪽으로 `speed`(초당)만큼 옮긴다. `accept` 이내로 도착했으면 `true`.
    pub fn step_towards(&mut self, target: DVec2, speed: f64, accept: f64) -> bool {
        let dt = self.dt;
        let Some(transform) = self.world.get_mut::<Transform>(self.entity) else {
            return false;
        };
        let here = transform.translation.truncate();
        let offset = target - here;
        let distance = offset.length();
        if distance <= accept {
            return true;
        }
        let step = (speed * dt).min(distance - accept);
        let next = here + offset / distance * step;
        transform.translation.x = next.x;
        transform.translation.y = next.y;
        distance - step <= accept + 1e-9
    }
}

/// 비헤이비어 트리의 태스크(잎 노드). 노드가 시작될 때마다 매개변수 원형을 복제해 새로 시작한다.
/// ```ignore
/// /// 목표 위치로 간다.
/// #[derive(Reflect, Clone, Default)]
/// struct MoveTo { target: KeyVec2, speed: f64 }
///
/// impl BtAction for MoveTo {
///     fn tick(&mut self, ctx: &mut BtContext) -> Status {
///         let Some(goal) = ctx.blackboard.vec2(&self.target) else { return Status::Failure };
///         if ctx.step_towards(goal, self.speed, 4.0) { Status::Success } else { Status::Running }
///     }
/// }
/// ```
pub trait BtAction: Send + Sync + 'static {
    /// 한 틱 실행. 처음 틱이 곧 시작이다.
    fn tick(&mut self, ctx: &mut BtContext<'_>) -> Status;

    /// 실행 중에 중단될 때. 기본은 아무것도 안 한다.
    fn abort(&mut self, ctx: &mut BtContext<'_>) {
        let _ = ctx;
    }
}

/// 데코레이터 조건이 바뀔 때 무엇을 중단하는가.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Reflect)]
pub enum Abort {
    /// 중단하지 않는다 (들어갈 때만 검사).
    #[default]
    Never,
    /// 이 가지가 실행 중에 조건이 거짓이 되면 이 가지를 중단한다.
    Itself,
    /// 낮은 우선순위 가지가 실행 중에 조건이 참이 되면 그것을 중단하고 이 가지로 (Selector 아래).
    LowerPriority,
    /// 둘 다.
    Both,
}

impl Abort {
    pub(crate) fn itself(self) -> bool {
        matches!(self, Self::Itself | Self::Both)
    }

    pub(crate) fn lower(self) -> bool {
        matches!(self, Self::LowerPriority | Self::Both)
    }
}

/// 비교 연산.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Reflect)]
pub enum Compare {
    /// `<`
    #[default]
    Less,
    /// `<=`
    LessOrEqual,
    /// `>`
    Greater,
    /// `>=`
    GreaterOrEqual,
    /// `==` (차이 1e-9 이하)
    Equal,
    /// `!=`
    NotEqual,
}

impl Compare {
    pub(crate) fn test(self, a: f64, b: f64) -> bool {
        match self {
            Self::Less => a < b,
            Self::LessOrEqual => a <= b,
            Self::Greater => a > b,
            Self::GreaterOrEqual => a >= b,
            Self::Equal => (a - b).abs() <= 1e-9,
            Self::NotEqual => (a - b).abs() > 1e-9,
        }
    }
}

/// 트리의 시작. 하나만 있고, 자식 하나를 계속 반복 실행한다.
#[derive(Debug, Clone, Default, Reflect)]
pub struct Root;

/// 자식을 0번부터 시도해 처음 성공하면 성공. 번호가 작을수록 우선순위가 높다.
#[derive(Debug, Clone, Default, Reflect)]
pub struct Selector;

/// 자식을 0번부터 차례로 실행해 모두 성공하면 성공, 하나라도 실패하면 실패.
#[derive(Debug, Clone, Default, Reflect)]
pub struct Sequence;

/// 블랙보드 키가 설정돼 있으면 자식을 실행한다.
#[derive(Debug, Clone, Default, Reflect)]
pub struct IfSet {
    /// 검사할 키
    pub key: KeyAny,
    /// 참이면 반대로 (설정돼 있지 않을 때 통과)
    pub negate: bool,
    /// 조건이 바뀌면 무엇을 중단하나
    pub abort: Abort,
}

/// 블랙보드 실수 값을 비교해 참이면 자식을 실행한다. 키가 없으면 거짓.
#[derive(Debug, Clone, Default, Reflect)]
pub struct IfCompare {
    /// 비교할 실수 키
    pub key: KeyFloat,
    /// 연산
    pub op: Compare,
    /// 비교 값
    pub value: f64,
    /// 조건이 바뀌면 무엇을 중단하나
    pub abort: Abort,
}

/// 블랙보드 참/거짓 값이 `value`와 같으면 자식을 실행한다. 키가 없으면 거짓.
#[derive(Debug, Clone, Default, Reflect)]
pub struct IfBool {
    /// 검사할 키
    pub key: KeyBool,
    /// 기대 값
    pub value: bool,
    /// 조건이 바뀌면 무엇을 중단하나
    pub abort: Abort,
}

/// 자식이 끝나면 `seconds` 동안 이 가지를 막는다 (실패로 처리).
#[derive(Debug, Clone, Reflect)]
pub struct Cooldown {
    /// 막는 시간 (초)
    pub seconds: f64,
}

impl Default for Cooldown {
    fn default() -> Self {
        Self { seconds: 1.0 }
    }
}

/// 정해진 시간 동안 기다린 뒤 성공.
#[derive(Debug, Clone, Reflect)]
pub struct Wait {
    /// 기다릴 시간 (초)
    pub seconds: f64,
    #[reflect(skip)]
    elapsed: f64,
}

impl Default for Wait {
    fn default() -> Self {
        Self {
            seconds: 1.0,
            elapsed: 0.0,
        }
    }
}

impl BtAction for Wait {
    fn tick(&mut self, ctx: &mut BtContext<'_>) -> Status {
        self.elapsed += ctx.dt;
        if self.elapsed + 1e-9 >= self.seconds {
            Status::Success
        } else {
            Status::Running
        }
    }
}

/// 블랙보드 키를 지우고 성공.
#[derive(Debug, Clone, Default, Reflect)]
pub struct ClearKey {
    /// 지울 키
    pub key: KeyAny,
}

impl BtAction for ClearKey {
    fn tick(&mut self, ctx: &mut BtContext<'_>) -> Status {
        ctx.blackboard.clear(self.key.name());
        Status::Success
    }
}

/// 블랙보드 참/거짓 값을 넣고 성공.
#[derive(Debug, Clone, Default, Reflect)]
pub struct SetBool {
    /// 넣을 키
    pub key: KeyBool,
    /// 값
    pub value: bool,
}

impl BtAction for SetBool {
    fn tick(&mut self, ctx: &mut BtContext<'_>) -> Status {
        ctx.blackboard
            .set(self.key.name(), crate::BbValue::Bool(self.value));
        Status::Success
    }
}

/// 블랙보드의 위치로 곧장 걸어간다. 도착하면 성공, 키가 없으면 실패.
#[derive(Debug, Clone, Reflect)]
pub struct MoveTo {
    /// 목표 위치 키
    pub target: KeyVec2,
    /// 초당 거리
    pub speed: f64,
    /// 이만큼 가까우면 도착
    pub accept_radius: f64,
}

impl Default for MoveTo {
    fn default() -> Self {
        Self {
            target: KeyVec2::default(),
            speed: 100.0,
            accept_radius: 4.0,
        }
    }
}

impl BtAction for MoveTo {
    fn tick(&mut self, ctx: &mut BtContext<'_>) -> Status {
        let Some(goal) = ctx.blackboard.vec2(&self.target) else {
            return Status::Failure;
        };
        if ctx.step_towards(goal, self.speed, self.accept_radius) {
            Status::Success
        } else {
            Status::Running
        }
    }
}

/// 블랙보드의 엔티티를 쫓아간다. 닿으면 성공, 대상이 없으면 실패.
#[derive(Debug, Clone, Reflect)]
pub struct Follow {
    /// 쫓을 엔티티 키
    pub target: KeyEntity,
    /// 초당 거리
    pub speed: f64,
    /// 이만큼 가까우면 닿음
    pub accept_radius: f64,
}

impl Default for Follow {
    fn default() -> Self {
        Self {
            target: KeyEntity::default(),
            speed: 100.0,
            accept_radius: 16.0,
        }
    }
}

impl BtAction for Follow {
    fn tick(&mut self, ctx: &mut BtContext<'_>) -> Status {
        let Some(goal) = ctx
            .blackboard
            .entity(&self.target)
            .and_then(|e| ctx.position_of(e))
        else {
            return Status::Failure;
        };
        if ctx.step_towards(goal, self.speed, self.accept_radius) {
            Status::Success
        } else {
            Status::Running
        }
    }
}

fn flow_in() -> PinSpec {
    PinSpec::new("in", FLOW)
}

fn child_out() -> PinSpec {
    PinSpec::new("child", FLOW).required()
}

/// 태스크 노드의 카탈로그 항목 (입력 핀 하나).
#[must_use]
pub fn task_spec<T: Reflect + Default>() -> NodeSpec {
    NodeSpec::of::<T>("task").input(flow_in())
}

/// 기본 제공 노드가 들어간 도메인.
#[must_use]
pub fn domain() -> DomainSpec {
    let mut d = DomainSpec::new(
        DOMAIN,
        EXTENSION,
        "비헤이비어 트리 (UE BehaviorTree). 자식 순서 = 출력 핀 번호, 변수 = 블랙보드 키",
    );
    d.acyclic = true;
    d.root_kind = Some("Root".to_owned());
    d.variable_types = [
        var_types::BOOL,
        var_types::INT,
        var_types::FLOAT,
        var_types::VEC2,
        var_types::ENTITY,
    ]
    .map(str::to_owned)
    .to_vec();
    d.add_node(NodeSpec::of::<Root>("root").output(child_out()));
    for spec in [
        NodeSpec::of::<Selector>("composite"),
        NodeSpec::of::<Sequence>("composite"),
    ] {
        d.add_node(
            spec.input(flow_in())
                .output(PinSpec::new("children", FLOW).variadic().required()),
        );
    }
    for spec in [
        NodeSpec::of::<IfSet>("decorator"),
        NodeSpec::of::<IfCompare>("decorator"),
        NodeSpec::of::<IfBool>("decorator"),
        NodeSpec::of::<Cooldown>("decorator"),
    ] {
        d.add_node(spec.input(flow_in()).output(child_out()));
    }
    d
}
