//! 실행 의미 테스트. UE `BehaviorTree` 문서의 동작(메모리형 Sequence/Selector, Observer Aborts)을 옮긴 것.

use std::sync::Arc;

use engine_ecs::{Entity, World};
use engine_graph::{Catalog, GraphDoc};
use engine_reflect::Reflect;
use engine_transform::Transform;
use glam::{DVec2, DVec3};

use crate::tree::factory;
use crate::{
    BbValue, Blackboard, BtAction, BtActions, BtContext, BtRunner, NodeResult, Status, build,
    compile,
};

/// 호출 기록.
#[derive(Default)]
struct ProbeLog(Vec<String>);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Reflect)]
enum Outcome {
    #[default]
    Success,
    Failure,
    /// 끝나지 않음
    Forever,
}

/// 기록을 남기는 테스트 태스크: `ticks`번 진행 중이다가 `result`.
#[derive(Debug, Clone, Default, Reflect)]
struct Probe {
    name: String,
    ticks: u32,
    result: Outcome,
    #[reflect(skip)]
    seen: u32,
}

impl BtAction for Probe {
    fn tick(&mut self, ctx: &mut BtContext<'_>) -> Status {
        if let Some(log) = ctx.world.resource_mut::<ProbeLog>() {
            log.0.push(self.name.clone());
        }
        self.seen += 1;
        if self.result == Outcome::Forever || self.seen <= self.ticks {
            return Status::Running;
        }
        if self.result == Outcome::Success {
            Status::Success
        } else {
            Status::Failure
        }
    }

    fn abort(&mut self, ctx: &mut BtContext<'_>) {
        if let Some(log) = ctx.world.resource_mut::<ProbeLog>() {
            log.0.push(format!("abort:{}", self.name));
        }
    }
}

struct Harness {
    world: World,
    entity: Entity,
    runner: BtRunner,
    bb: Blackboard,
    dt: f64,
}

fn setup() -> (Catalog, BtActions) {
    let mut domain = crate::domain();
    let mut actions = BtActions::default();
    domain.add_node(crate::task_spec::<Probe>());
    actions
        .factories
        .insert("Probe".to_owned(), factory::<Probe>);
    for (spec, f) in [
        (
            crate::task_spec::<crate::Wait>(),
            factory::<crate::Wait> as crate::tree::ActionFactory,
        ),
        (
            crate::task_spec::<crate::MoveTo>(),
            factory::<crate::MoveTo>,
        ),
        (
            crate::task_spec::<crate::ClearKey>(),
            factory::<crate::ClearKey>,
        ),
    ] {
        actions.factories.insert(spec.name.clone(), f);
        domain.add_node(spec);
    }
    let mut catalog = Catalog::new();
    catalog.domains.insert(crate::DOMAIN.to_owned(), domain);
    (catalog, actions)
}

/// 노드와 엣지만 적은 그래프 텍스트.
fn graph(variables: &str, nodes: &str, edges: &str) -> String {
    format!(
        r#"(version: 1, domain: "behavior_tree", variables: {{{variables}}}, nodes: {{{nodes}}}, edges: [{edges}])"#
    )
}

fn harness(text: &str) -> Harness {
    let (catalog, actions) = setup();
    let doc = GraphDoc::parse(text).unwrap_or_else(|e| panic!("{e}"));
    let tree =
        compile(&doc, "test.bt.ron", &catalog, &actions).unwrap_or_else(|e| panic!("{e:#?}"));
    let mut world = World::new();
    world.insert_resource(ProbeLog::default());
    let entity = world.spawn(Transform::default());
    let mut h = Harness {
        world,
        entity,
        runner: BtRunner::default(),
        bb: Blackboard::default(),
        dt: 0.1,
    };
    h.runner
        .set_tree(Arc::new(tree), &mut h.world, entity, &mut h.bb, h.dt);
    h
}

impl Harness {
    fn tick(&mut self) {
        self.runner
            .tick(&mut self.world, self.entity, &mut self.bb, self.dt);
    }

    /// 지난 기록을 가져가고 비운다.
    fn log(&mut self) -> Vec<String> {
        self.world
            .resource_mut::<ProbeLog>()
            .map_or_else(Vec::new, |l| std::mem::take(&mut l.0))
    }

    fn leaf(&self) -> Option<String> {
        self.runner.active_leaf().map(str::to_owned)
    }
}

fn probe(id: &str, ticks: u32, result: &str) -> String {
    format!(r#""{id}": (kind: "Probe", params: (name: "{id}", ticks: {ticks}, result: {result})),"#)
}

#[test]
fn sequence_remembers_running_child() {
    let mut h = harness(&graph(
        "",
        &format!(
            r#""root": (kind: "Root"), "seq": (kind: "Sequence"), {} {}"#,
            probe("a", 2, "Success"),
            probe("b", 0, "Success")
        ),
        r#"(from: "root.child", to: "seq.in"), (from: "seq.0", to: "a.in"), (from: "seq.1", to: "b.in")"#,
    ));
    h.tick();
    h.tick();
    assert_eq!(h.leaf().as_deref(), Some("a"));
    h.tick();
    assert_eq!(
        h.log(),
        ["a", "a", "a", "b"],
        "a가 끝난 뒤 같은 틱에 b, a를 처음부터 다시 돌리지 않음"
    );
    assert_eq!(h.leaf(), None, "트리가 한 바퀴 끝남");
    assert_eq!(h.runner.last_result("seq"), Some(NodeResult::Success));
    h.tick();
    assert_eq!(h.log(), ["a"], "루트는 끝나면 처음부터 다시");
}

#[test]
fn selector_stops_at_first_success() {
    let mut h = harness(&graph(
        "",
        &format!(
            r#""root": (kind: "Root"), "sel": (kind: "Selector"), {} {} {}"#,
            probe("a", 0, "Failure"),
            probe("b", 1, "Success"),
            probe("c", 0, "Success")
        ),
        r#"(from: "root.child", to: "sel.in"), (from: "sel.0", to: "a.in"), (from: "sel.1", to: "b.in"), (from: "sel.2", to: "c.in")"#,
    ));
    h.tick();
    h.tick();
    assert_eq!(
        h.log(),
        ["a", "b", "b"],
        "실패한 a는 다시 보지 않고 실행 중인 b에서 이어 감, c는 실행 안 함"
    );
    assert_eq!(h.runner.last_result("sel"), Some(NodeResult::Success));
}

/// 순찰 중 적 발견 → 추격 (UE: Blackboard 데코레이터 Observer Aborts = Lower Priority).
fn chase_or_patrol(abort: &str) -> Harness {
    harness(&graph(
        r#""enemy": Entity"#,
        &format!(
            r#""root": (kind: "Root"), "sel": (kind: "Selector"),
               "seen": (kind: "IfSet", params: (key: "enemy", abort: {abort})),
               {} {}"#,
            probe("chase", 0, "Forever"),
            probe("patrol", 3, "Success"),
        ),
        r#"(from: "root.child", to: "sel.in"), (from: "sel.0", to: "seen.in"), (from: "seen.child", to: "chase.in"), (from: "sel.1", to: "patrol.in")"#,
    ))
}

#[test]
fn lower_priority_abort_switches_branch() {
    let mut h = chase_or_patrol("LowerPriority");
    h.tick();
    assert_eq!(h.leaf().as_deref(), Some("patrol"));
    let enemy = h.entity;
    h.bb.set("enemy", BbValue::Entity(enemy));
    h.tick();
    assert_eq!(
        h.log(),
        ["patrol", "abort:patrol", "chase"],
        "같은 틱에 순찰 중단 → 추격 시작"
    );
    assert_eq!(h.leaf().as_deref(), Some("chase"));
    assert_eq!(h.runner.last_result("patrol"), Some(NodeResult::Aborted));
    // LowerPriority만이면 조건이 깨져도 추격을 중단하지 않는다
    h.bb.clear("enemy");
    h.tick();
    assert_eq!(h.log(), ["chase"]);
    let history: Vec<(String, String)> = h
        .runner
        .history()
        .map(|t| (t.from.clone(), t.to.clone()))
        .collect();
    assert_eq!(
        history,
        [
            (String::new(), "patrol".to_owned()),
            ("patrol".to_owned(), "chase".to_owned())
        ]
    );
}

#[test]
fn self_abort_stops_branch_when_condition_breaks() {
    let mut h = chase_or_patrol("Both");
    h.bb.set("enemy", BbValue::Int(1));
    h.tick();
    assert_eq!(h.log(), ["chase"]);
    h.bb.clear("enemy");
    h.tick();
    assert_eq!(
        h.log(),
        ["abort:chase", "patrol"],
        "조건이 깨지면 추격 중단 → 같은 틱에 다음 자식(순찰)"
    );
    assert_eq!(h.runner.last_result("seen"), Some(NodeResult::Failure));
}

#[test]
fn no_abort_waits_for_branch_to_finish() {
    let mut h = chase_or_patrol("Never");
    h.tick();
    h.bb.set("enemy", BbValue::Int(1));
    h.tick();
    h.tick();
    assert_eq!(
        h.log(),
        ["patrol", "patrol", "patrol"],
        "abort 없음: 순찰이 끝날 때까지 추격으로 바꾸지 않음"
    );
    h.tick(); // 순찰 성공 → 루트 한 바퀴 끝
    h.tick();
    assert_eq!(
        h.log(),
        ["patrol", "chase"],
        "다음 바퀴에서 조건을 보고 추격"
    );
}

#[test]
fn compare_and_cooldown() {
    let mut h = harness(&graph(
        r#""hp": Float"#,
        &format!(
            r#""root": (kind: "Root"), "sel": (kind: "Selector"),
               "low": (kind: "IfCompare", params: (key: "hp", op: Less, value: 30)),
               "cool": (kind: "Cooldown", params: (seconds: 0.35)),
               {} {}"#,
            probe("heal", 0, "Success"),
            probe("idle", 0, "Success"),
        ),
        r#"(from: "root.child", to: "sel.in"), (from: "sel.0", to: "low.in"), (from: "low.child", to: "cool.in"),
           (from: "cool.child", to: "heal.in"), (from: "sel.1", to: "idle.in")"#,
    ));
    h.tick();
    assert_eq!(h.log(), ["idle"], "hp 키가 없으면 비교는 거짓");
    h.bb.set("hp", BbValue::Float(10.0));
    for _ in 0..5 {
        h.tick();
    }
    // 0.1초 틱: heal(t=0.2) → 0.35초 쿨다운 → t=0.3, 0.4, 0.5 idle → t=0.6 heal
    assert_eq!(h.log(), ["heal", "idle", "idle", "idle", "heal"]);
}

#[test]
fn wait_and_move_to() {
    let mut h = harness(&graph(
        r#""goal": Vec2"#,
        r#""root": (kind: "Root"), "seq": (kind: "Sequence"), "wait": (kind: "Wait", params: (seconds: 0.25)),
           "go": (kind: "MoveTo", params: (target: "goal", speed: 50, accept_radius: 1.0)), "clear": (kind: "ClearKey", params: (key: "goal"))"#,
        r#"(from: "root.child", to: "seq.in"), (from: "seq.0", to: "wait.in"), (from: "seq.1", to: "go.in"), (from: "seq.2", to: "clear.in")"#,
    ));
    h.bb.set("goal", BbValue::Vec2(DVec2::new(20.0, 0.0)));
    h.tick();
    h.tick();
    assert_eq!(h.leaf().as_deref(), Some("wait"));
    h.tick(); // 0.3초 ≥ 0.25 → 같은 틱에 이동 시작 (5칸)
    let x = |h: &Harness| {
        h.world
            .get::<Transform>(h.entity)
            .map_or(f64::NAN, |t| t.translation.x)
    };
    assert!((x(&h) - 5.0).abs() < 1e-9, "x = {}", x(&h));
    for _ in 0..3 {
        h.tick();
    }
    assert!(
        (x(&h) - 19.0).abs() < 1e-9,
        "도착 반경 1 → 19에서 멈춤: {}",
        x(&h)
    );
    assert!(!h.bb.is_set("goal"), "도착 후 ClearKey");
    let _ = DVec3::ZERO;
}

#[test]
fn compile_rejects_bad_graphs() {
    let (catalog, mut actions) = setup();
    let text = graph(
        "",
        r#""root": (kind: "Root"), "x": (kind: "Probe")"#,
        r#"(from: "root.child", to: "x.in")"#,
    );
    let doc = GraphDoc::parse(&text).unwrap_or_else(|e| panic!("{e}"));
    assert!(compile(&doc, "t", &catalog, &actions).is_ok());
    actions.factories.remove("Probe");
    let error = compile(&doc, "t", &catalog, &actions)
        .err()
        .unwrap_or_default();
    assert_eq!(
        error,
        ["nodes.x: 액션 Probe가 등록되지 않았습니다 (register_bt_action)"]
    );
    let text = graph(
        "",
        r#""root": (kind: "Root"), "x": (kind: "Wait", params: (seconds: "long"))"#,
        r#"(from: "root.child", to: "x.in")"#,
    );
    let doc = GraphDoc::parse(&text).unwrap_or_else(|e| panic!("{e}"));
    let error = compile(&doc, "t", &catalog, &actions)
        .err()
        .unwrap_or_default();
    assert_eq!(error.len(), 1);
    assert!(
        error[0].starts_with("nodes.x.params.seconds: 실수 값이어야"),
        "{error:?}"
    );
}

#[test]
fn build_fills_defaults_and_converts() {
    let wait: crate::Wait =
        build(&[("seconds".to_owned(), engine_reflect::Value::Int(2))]).unwrap_or_default();
    assert!((wait.seconds - 2.0).abs() < f64::EPSILON);
    let go: crate::MoveTo = build(&[(
        "target".to_owned(),
        engine_reflect::Value::String("goal".to_owned()),
    )])
    .unwrap_or_default();
    assert_eq!(go.target.name(), "goal");
    assert!(
        (go.speed - 100.0).abs() < f64::EPSILON,
        "적지 않은 값은 기본값"
    );
    assert!(build::<crate::Wait>(&[("nope".to_owned(), engine_reflect::Value::Unit)]).is_err());
}

/// 높은 우선순위 가지가 조건이 참인 채로 실패해도, 낮은 가지를 매 틱 중단하지 않는다 (조건이 거짓 → 참으로 바뀔 때만).
#[test]
fn lower_priority_abort_fires_only_on_condition_change() {
    let mut h = harness(&graph(
        r#""target": Entity"#,
        &format!(
            r#""root": (kind: "Root"), "sel": (kind: "Selector"),
               "seen": (kind: "IfSet", params: (key: "target", abort: LowerPriority)),
               "seq": (kind: "Sequence"), "wait": (kind: "Wait", params: (seconds: 0.25)),
               {} {}"#,
            probe("attack", 0, "Failure"),
            probe("after", 0, "Success"),
        ),
        r#"(from: "root.child", to: "sel.in"), (from: "sel.0", to: "seen.in"), (from: "seen.child", to: "attack.in"),
           (from: "sel.1", to: "seq.in"), (from: "seq.0", to: "wait.in"), (from: "seq.1", to: "after.in")"#,
    ));
    let target = h.entity;
    h.bb.set("target", BbValue::Entity(target));
    h.tick();
    assert_eq!(h.log(), ["attack"], "조건은 참이지만 공격이 실패 → 기다림");
    assert_eq!(h.leaf().as_deref(), Some("wait"));
    h.tick();
    assert_eq!(
        h.log(),
        Vec::<String>::new(),
        "조건이 계속 참이면 중단하지 않음"
    );
    h.tick(); // 0.3초 ≥ 0.25 → 기다림 끝 → after
    assert_eq!(h.log(), ["after"], "Wait가 끝까지 감");
    assert_eq!(h.runner.last_result("wait"), Some(NodeResult::Success));

    // 거짓 → 참으로 바뀌면 여전히 중단한다
    h.bb.clear("target");
    h.tick();
    assert_eq!(h.leaf().as_deref(), Some("wait"));
    h.bb.set("target", BbValue::Entity(target));
    h.tick();
    assert_eq!(h.log(), ["attack"], "조건이 참이 되자 높은 우선순위 가지로");
    assert_eq!(h.runner.last_result("wait"), Some(NodeResult::Running));
}

/// 트리를 쓰는 엔티티가 없을 때 바뀐 파일도 캐시에 반영된다 (변경 알림을 버리지 않음).
#[test]
fn changed_graph_reloads_without_entities() {
    use engine_asset::{AssetRef, AssetServer, Assets, Image, LoadMode};

    let root = std::env::temp_dir()
        .join(format!("rustengine-ai-reload-{}", std::process::id()))
        .join("assets");
    let file = root.join("t.bt.ron");
    let write = |text: &str| {
        engine_platform::fs::write_output_file(&file, text.as_bytes())
            .unwrap_or_else(|e| panic!("{e}"));
    };
    write(&graph(
        "",
        &format!(r#""root": (kind: "Root"), {}"#, probe("a", 0, "Success")),
        r#"(from: "root.child", to: "a.in")"#,
    ));
    let (catalog, actions) = setup();
    let mut server = AssetServer::new(root.clone(), LoadMode::Sync, true);
    let id = server
        .resolve(&AssetRef::path("t.bt.ron"))
        .unwrap_or_else(|| panic!("색인에 없음"));
    let mut world = World::new();
    world.insert_resource(server);
    world.insert_resource(engine_graph::GraphCatalog(catalog));
    world.insert_resource(actions);
    world.insert_resource(crate::BtTrees::default());
    let len = |world: &World| {
        world
            .resource::<crate::BtTrees>()
            .and_then(|t| t.entries.get(&id))
            .and_then(|e| e.tree.as_ref())
            .map_or(0, |t| t.len())
    };
    crate::tree_for(&mut world, id, false);
    assert_eq!(len(&world), 2);

    write(&graph(
        "",
        &format!(
            r#""root": (kind: "Root"), "seq": (kind: "Sequence"), {} {}"#,
            probe("a", 0, "Success"),
            probe("b", 0, "Success")
        ),
        r#"(from: "root.child", to: "seq.in"), (from: "seq.0", to: "a.in"), (from: "seq.1", to: "b.in")"#,
    ));
    let mut images = Assets::<Image>::default();
    // 감시 스레드는 0.3초 간격으로 본다
    for _ in 0..50 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        if let Some(server) = world.resource_mut::<AssetServer>() {
            server.poll(&mut images);
        }
        crate::run_trees(&mut world);
        if len(&world) == 4 {
            break;
        }
    }
    assert_eq!(len(&world), 4, "엔티티가 없어도 바뀐 트리로 캐시를 갱신");
}
