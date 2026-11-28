use engine_reflect::{Reflect, Value};

use crate::{
    Catalog, DomainSpec, GraphDoc, KeyEntity, KeyVec2, Layout, NodeDoc, NodeSpec, ParamType,
    PinSpec, Severity, auto_layout, check, diff, has_errors, layout_path, var_types,
};

/// 목표 위치로 간다.
///
/// 도착하면 성공.
#[derive(Reflect)]
struct MoveTo {
    /// 목표 위치 변수
    target: KeyVec2,
    /// 초당 거리
    speed: f64,
}

impl Default for MoveTo {
    fn default() -> Self {
        Self {
            target: KeyVec2("goal".to_owned()),
            speed: 100.0,
        }
    }
}

/// 엔티티를 쫓는다.
#[derive(Reflect, Default)]
struct Chase {
    /// 대상 변수
    who: KeyEntity,
}

/// 기다린다.
#[derive(Reflect)]
struct Wait {
    /// 초
    seconds: f32,
}

impl Default for Wait {
    fn default() -> Self {
        Self { seconds: 1.0 }
    }
}

#[derive(Reflect, Default, Clone, Copy)]
enum Mode {
    #[default]
    Fast,
    Slow,
}

/// 모드가 있는 노드.
#[derive(Reflect, Default)]
struct Moody {
    /// 모드
    mode: Mode,
    /// 켜짐
    on: bool,
    /// 횟수
    count: u32,
}

fn flow() -> PinSpec {
    PinSpec::new("in", "flow")
}

fn bt() -> DomainSpec {
    let mut d = DomainSpec::new("bt", ".bt.ron", "테스트 트리");
    d.acyclic = true;
    d.root_kind = Some("Root".to_owned());
    d.variable_types = [
        var_types::BOOL,
        var_types::FLOAT,
        var_types::VEC2,
        var_types::ENTITY,
    ]
    .map(str::to_owned)
    .to_vec();
    d.add_node(
        NodeSpec::new("Root", "root", "시작").output(PinSpec::new("child", "flow").required()),
    );
    for name in ["Selector", "Sequence"] {
        d.add_node(
            NodeSpec::new(name, "composite", "복합")
                .input(flow())
                .output(PinSpec::new("children", "flow").variadic().required()),
        );
    }
    d.add_node(NodeSpec::of::<MoveTo>("task").input(flow()));
    d.add_node(NodeSpec::of::<Chase>("task").input(flow()));
    d.add_node(NodeSpec::of::<Wait>("task").input(flow()));
    d.add_node(NodeSpec::of::<Moody>("task").input(flow()));
    d
}

/// 핀 타입이 있는 도메인 (셰이더 그래프 같은).
fn math() -> DomainSpec {
    let mut d = DomainSpec::new("math", ".math.ron", "값 그래프");
    d.add_node(NodeSpec::new("Number", "value", "수").output(PinSpec::new("out", "float").multi()));
    d.add_node(NodeSpec::new("Color", "value", "색").output(PinSpec::new("out", "color").multi()));
    d.add_node(
        NodeSpec::new("Add", "op", "더하기")
            .input(PinSpec::new("a", "float").required())
            .input(PinSpec::new("b", "float").required())
            .output(PinSpec::new("out", "float").multi()),
    );
    d.add_node(NodeSpec::new("Show", "out", "출력").input(PinSpec::new("value", "any").required()));
    d
}

fn catalog() -> Catalog {
    let mut c = Catalog::new();
    c.domains.insert("bt".to_owned(), bt());
    c.domains.insert("math".to_owned(), math());
    c
}

const GOOD: &str = r#"(
    version: 1,
    domain: "bt",
    variables: {
        "goal": Vec2,
        "player": Entity,
    },
    nodes: {
        "chase": (kind: "Chase", params: (who: "player")),
        "go": (kind: "MoveTo", params: (target: "goal", speed: 140.0)),
        "root": (kind: "Root"),
        "sel": (kind: "Selector", comment: "추격 우선"),
        "seq": (kind: "Sequence"),
        "wait": (kind: "Wait"),
    },
    edges: [
        (from: "root.child", to: "sel.in"),
        (from: "sel.0", to: "chase.in"),
        (from: "sel.1", to: "seq.in"),
        (from: "seq.0", to: "go.in"),
        (from: "seq.1", to: "wait.in"),
    ],
)
"#;

fn good() -> GraphDoc {
    GraphDoc::parse(GOOD).unwrap_or_else(|e| panic!("{e}"))
}

fn issues_of(text: &str) -> Vec<String> {
    let doc = GraphDoc::parse(text).unwrap_or_else(|e| panic!("{e}"));
    check(&doc, &catalog())
        .iter()
        .map(ToString::to_string)
        .collect()
}

/// GOOD를 고친 그래프의 문제.
fn issues_with(edit: impl FnOnce(&mut GraphDoc)) -> Vec<String> {
    let mut doc = good();
    edit(&mut doc);
    check(&doc, &catalog())
        .iter()
        .map(ToString::to_string)
        .collect()
}

fn assert_one(issues: &[String], needle: &str) {
    assert!(
        issues.iter().any(|i| i.contains(needle)),
        "{needle:?}가 들어간 문제가 없음: {issues:#?}"
    );
}

#[test]
fn canonical_round_trip() {
    let doc = good();
    assert_eq!(doc.to_ron(), GOOD, "정규형 텍스트는 읽고 쓰면 그대로");
    // 순서를 섞어 적어도 정규형은 같다
    let shuffled = r#"(version: 1, domain: "bt",
        edges: [(from: "seq.1", to: "wait.in"), (from: "sel.1", to: "seq.in"), (from: "root.child", to: "sel.in"),
                (from: "seq.0", to: "go.in"), (from: "sel.0", to: "chase.in")],
        nodes: {"wait": (kind: "Wait"), "seq": (kind: "Sequence"), "sel": (kind: "Selector", comment: "추격 우선"),
                "root": (kind: "Root"), "go": (kind: "MoveTo", params: (target: "goal", speed: 140.0)),
                "chase": (kind: "Chase", params: (who: "player"))},
        variables: {"player": Entity, "goal": Vec2})"#;
    assert_eq!(
        GraphDoc::parse(shuffled).map(|d| d.to_ron()),
        Ok(GOOD.to_owned())
    );
}

#[test]
fn numbered_pins_sort_by_number() {
    let mut doc = GraphDoc::new("bt");
    for i in [10, 2, 0, 1] {
        doc.edges.push(crate::Edge::new(
            crate::PinRef::new("sel", i.to_string()),
            crate::PinRef::new(format!("n{i}"), "in"),
        ));
    }
    doc.normalize();
    let order: Vec<String> = doc.edges.iter().map(|e| e.from.pin.clone()).collect();
    assert_eq!(order, ["0", "1", "2", "10"]);
}

#[test]
fn parse_errors_have_locations() {
    let err = GraphDoc::parse("(version: 1, domain: \"bt\", nodes: {\"a\": (kind: )})").err();
    assert!(
        err.is_some_and(|e| e.to_string().starts_with("1:")),
        "문법 오류는 줄:칸"
    );
    let err = GraphDoc::parse(
        r#"(version: 1, domain: "bt", nodes: {"a": (kind: "Wait"), "a": (kind: "Wait")})"#,
    );
    assert_eq!(
        err.map_err(|e| e.to_string()),
        Err("1:60: 맵 키가 두 번 나옵니다".to_owned())
    );
    let err = GraphDoc::parse(r#"(version: 1, domain: "bt", edges: [(from: "root", to: "a.in")])"#);
    assert!(err.is_err_and(|e| e.to_string().contains("edges.0.from")));
    let err = GraphDoc::parse(r#"(domain: "bt")"#);
    assert!(err.is_err_and(|e| e.to_string().contains("version")));
}

#[test]
fn good_graph_has_no_issues() {
    assert_eq!(check(&good(), &catalog()), Vec::new());
}

#[test]
fn unknown_kinds_and_params() {
    let issues = issues_with(|d| {
        d.nodes.insert("x".to_owned(), NodeDoc::new("MoveToo"));
    });
    assert_one(
        &issues,
        "nodes.x.kind: 모르는 노드 종류 \"MoveToo\" (혹시 MoveTo?)",
    );
    let issues = issues_with(|d| {
        if let Some(n) = d.nodes.get_mut("go") {
            n.set_param("sped", Value::F64(1.0));
        }
    });
    assert_one(
        &issues,
        "nodes.go.params.sped: MoveTo에 없는 매개변수 (혹시 speed?)",
    );
}

#[test]
fn param_value_types() {
    let cases: [(&str, Value, &str); 5] = [
        ("speed", Value::String("fast".to_owned()), "실수 값이어야"),
        (
            "target",
            Value::String("player".to_owned()),
            "변수 \"player\"는 Entity 타입인데 여기에는 Vec2가 필요",
        ),
        (
            "target",
            Value::String("gaol".to_owned()),
            "variables에 없습니다 (혹시 goal?)",
        ),
        ("target", Value::F64(1.0), "변수 이름(문자열)이어야"),
        ("speed", Value::Int(3), ""),
    ];
    for (param, value, needle) in cases {
        let issues = issues_with(|d| {
            if let Some(n) = d.nodes.get_mut("go") {
                n.set_param(param, value);
            }
        });
        if needle.is_empty() {
            assert!(issues.is_empty(), "정수는 실수 자리에 받는다: {issues:?}");
        } else {
            assert_one(&issues, needle);
        }
    }
    let moody = |mode: Value, on: Value, count: Value| {
        issues_with(|d| {
            d.nodes.insert(
                "m".to_owned(),
                NodeDoc::new("Moody")
                    .with("mode", mode)
                    .with("on", on)
                    .with("count", count),
            );
            d.edges.push(crate::Edge::new(
                crate::PinRef::new("seq", "2"),
                crate::PinRef::new("m", "in"),
            ));
        })
    };
    assert_eq!(
        moody(
            Value::String("Slow".to_owned()),
            Value::Bool(true),
            Value::Int(2)
        ),
        Vec::<String>::new()
    );
    assert_one(
        &moody(
            Value::String("Slwo".to_owned()),
            Value::Bool(true),
            Value::Int(2),
        ),
        "Slwo (혹시 Slow?): 다음 중 하나여야 합니다: Fast, Slow",
    );
    assert_one(
        &moody(
            Value::String("Fast".to_owned()),
            Value::Int(1),
            Value::Int(2),
        ),
        "bool 값이어야",
    );
    assert_one(
        &moody(
            Value::String("Fast".to_owned()),
            Value::Bool(false),
            Value::F64(2.5),
        ),
        "정수 값이어야",
    );
}

#[test]
fn missing_key_params_use_default_name() {
    // 기본값이 빈 이름인 변수 매개변수를 빠뜨리면 필수 항목 오류
    let issues = issues_with(|d| {
        if let Some(n) = d.nodes.get_mut("chase") {
            n.params.clear();
        }
    });
    assert_one(&issues, "nodes.chase.params.who: 변수 이름이 필요합니다");
    // 기본 이름(goal)이 variables에 있으면 문제 없음
    let issues = issues_with(|d| {
        if let Some(n) = d.nodes.get_mut("go") {
            n.params.retain(|(k, _)| k != "target");
        }
    });
    assert!(issues.is_empty(), "{issues:?}");
    // 기본 이름이 variables에 없으면 그 이름으로 검사
    let issues = issues_with(|d| {
        if let Some(n) = d.nodes.get_mut("go") {
            n.params.retain(|(k, _)| k != "target");
        }
        d.variables.remove("goal");
    });
    assert_one(
        &issues,
        "nodes.go.params.target: 변수 \"goal\"가 variables에 없습니다",
    );
}

#[test]
fn bad_variables() {
    let issues = issues_with(|d| {
        d.variables.insert("hp".to_owned(), "Flaot".to_owned());
    });
    assert_one(&issues, "variables.hp: 모르는 타입 Flaot (혹시 Float?)");
}

#[test]
fn bad_edges() {
    let add = |from: (&str, &str), to: (&str, &str)| {
        issues_with(|d| {
            d.edges.push(crate::Edge::new(
                crate::PinRef::new(from.0, from.1),
                crate::PinRef::new(to.0, to.1),
            ));
        })
    };
    assert_one(
        &add(("nope", "0"), ("go", "in")),
        "노드 \"nope\"가 없습니다",
    );
    assert_one(
        &add(("go", "out"), ("wait", "in")),
        "핀 go.out이 없습니다 (MoveTo 출력: 없음)",
    );
    assert_one(
        &add(("seq", "in"), ("wait", "in")),
        "입력 핀입니다: 엣지는 출력 → 입력",
    );
    // 부모가 둘
    assert_one(
        &add(("sel", "2"), ("go", "in")),
        "핀 go.in에 부모(들어오는 연결)는 하나만",
    );
    // 같은 번호 핀에 둘
    assert_one(
        &add(("seq", "1"), ("chase", "in")),
        "핀 seq.1에 연결은 하나만",
    );
}

#[test]
fn structure_rules() {
    // 순환: seq → sel (sel → seq가 이미 있음)
    let issues = issues_with(|d| {
        d.edges.retain(|e| e.to.node != "wait");
        d.edges.push(crate::Edge::new(
            crate::PinRef::new("seq", "1"),
            crate::PinRef::new("sel", "in"),
        ));
    });
    assert_one(&issues, "순환이 있습니다: sel → seq → sel");
    // 필수 핀 끊김 + 닿지 않는 노드
    let issues = issues_with(|d| d.edges.retain(|e| e.from.node != "seq"));
    assert_one(&issues, "nodes.seq: 출력 핀 0번에 연결이 필요합니다");
    assert_one(&issues, "경고 nodes.wait: root에서 닿지 않아");
    // 번호 빈칸
    let issues = issues_with(|d| {
        for e in &mut d.edges {
            if e.from.node == "seq" && e.from.pin == "1" {
                e.from.pin = "3".to_owned();
            }
        }
    });
    assert_one(&issues, "출력 번호 핀에 빈칸이 있습니다: 1번 없이 3번");
    // 루트 둘 / 없음
    assert_one(
        &issues_with(|d| {
            d.nodes.insert("root2".to_owned(), NodeDoc::new("Root"));
        }),
        "Root 노드는 하나만",
    );
    assert_one(
        &issues_with(|d| {
            d.nodes.remove("root");
        }),
        "Root 노드가 하나 있어야 합니다",
    );
    // 경고만 있으면 오류 아님
    let doc = {
        let mut d = good();
        d.nodes.insert("spare".to_owned(), NodeDoc::new("Wait"));
        d
    };
    let issues = check(&doc, &catalog());
    assert!(issues.iter().all(|i| i.severity == Severity::Warning) && !has_errors(&issues));
}

#[test]
fn pin_types() {
    let text = |edges: &str| {
        format!(
            r#"(version: 1, domain: "math", nodes: {{"n": (kind: "Number"), "c": (kind: "Color"), "add": (kind: "Add"), "show": (kind: "Show")}},
               edges: [{edges}])"#
        )
    };
    let ok = issues_of(&text(
        r#"(from: "n.out", to: "add.a"), (from: "n.out", to: "add.b"), (from: "add.out", to: "show.value")"#,
    ));
    assert!(ok.iter().all(|i| !i.starts_with("오류")), "{ok:?}");
    let bad = issues_of(&text(
        r#"(from: "c.out", to: "add.a"), (from: "n.out", to: "add.b"), (from: "c.out", to: "show.value")"#,
    ));
    assert_one(&bad, "핀 타입이 다릅니다: c.out (color) → add.a (float)");
    assert_eq!(
        bad.iter().filter(|i| i.contains("타입이 다릅니다")).count(),
        1,
        "any 핀은 아무 타입이나: {bad:?}"
    );
    let missing = issues_of(&text(r#"(from: "n.out", to: "add.a")"#));
    assert_one(&missing, "입력 핀 b에 연결이 필요합니다");
}

#[test]
fn unknown_domain() {
    let issues = issues_of(r#"(version: 1, domain: "shader")"#);
    assert_one(&issues, "모르는 도메인 \"shader\" (있는 것: bt, math)");
    let issues = issues_of(r#"(version: 9, domain: "bt", nodes: {"root": (kind: "Root")})"#);
    assert_one(&issues, "형식 1까지");
}

#[test]
fn diff_is_semantic() {
    let a = good();
    let mut b = good();
    // 기본값을 적어도 차이 없음 (Wait.seconds 기본 1.0)
    if let Some(n) = b.nodes.get_mut("wait") {
        n.set_param("seconds", Value::F64(1.0));
    }
    assert_eq!(diff(&a, &b, Some(&catalog())), Vec::new());
    assert_eq!(
        diff(&a, &b, None).len(),
        1,
        "카탈로그 없이는 적힌 그대로 비교"
    );
    if let Some(n) = b.nodes.get_mut("go") {
        n.set_param("speed", Value::F64(120.0));
    }
    b.nodes.insert("flee".to_owned(), NodeDoc::new("Wait"));
    b.edges.retain(|e| e.to.node != "wait");
    b.edges.push(crate::Edge::new(
        crate::PinRef::new("seq", "1"),
        crate::PinRef::new("flee", "in"),
    ));
    b.variables.insert("goal".to_owned(), "Entity".to_owned());
    let text: Vec<String> = diff(&a, &b, Some(&catalog()))
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(
        text,
        [
            "~ variables.goal: Vec2 → Entity",
            "+ nodes.flee  Wait",
            "~ nodes.go.params.speed: 140.0 → 120.0",
            "- edges  seq.1 → wait.in",
            "+ edges  seq.1 → flee.in",
        ]
    );
}

#[test]
fn catalog_from_reflection() {
    let spec = NodeSpec::of::<MoveTo>("task");
    assert_eq!(spec.name, "MoveTo");
    assert_eq!(spec.summary(), "목표 위치로 간다.");
    let names: Vec<(&str, &ParamType, &str)> = spec
        .params
        .iter()
        .map(|p| (p.name.as_str(), &p.ty, p.default.as_str()))
        .collect();
    assert_eq!(
        names,
        [
            (
                "target",
                &ParamType::Key(Some("Vec2".to_owned())),
                "(\"goal\")"
            ),
            ("speed", &ParamType::Float, "100.0"),
        ]
    );
    let moody = NodeSpec::of::<Moody>("task");
    assert_eq!(
        moody.params[0].ty,
        ParamType::Enum(vec!["Fast".to_owned(), "Slow".to_owned()])
    );
    assert_eq!(moody.params[2].ty, ParamType::Int);
    // JSON 왕복 (rengine이 읽는 파일)
    let json = serde_json::to_string(&catalog()).unwrap_or_default();
    assert_eq!(serde_json::from_str::<Catalog>(&json).ok(), Some(catalog()));
}

#[test]
fn layout_sidecar() {
    assert_eq!(layout_path("ai/guard.bt.ron"), "ai/guard.bt.layout.ron");
    let auto = auto_layout(&good());
    let pos = |id: &str| auto.nodes.get(id).copied().unwrap_or([f32::NAN; 2]);
    assert_eq!(pos("root")[0], 0.0);
    assert_eq!(pos("sel")[0], crate::COLUMN);
    assert_eq!(pos("go")[0], 3.0 * crate::COLUMN);
    assert!(
        pos("chase")[1] < pos("go")[1] && pos("go")[1] < pos("wait")[1],
        "자식 순서 = 위에서 아래"
    );
    assert_eq!(
        pos("seq")[1],
        f32::midpoint(pos("go")[1], pos("wait")[1]),
        "부모는 자식들 가운데"
    );
    let text = auto.to_ron();
    assert_eq!(Layout::parse(&text).map(|l| l.to_ron()), Ok(text));
    // 위치를 일부만 가진 레이아웃 → 나머지 채움, 없어진 노드 지움
    let mut partial = Layout::default();
    partial.nodes.insert("root".to_owned(), [5.0, 5.0]);
    partial.nodes.insert("gone".to_owned(), [0.0, 0.0]);
    partial.fill(&good());
    assert_eq!(partial.nodes.len(), 6);
    assert_eq!(partial.nodes.get("root"), Some(&[5.0, 5.0]));
}
