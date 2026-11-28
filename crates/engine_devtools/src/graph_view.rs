//! 그래프 뷰 (F4): 도메인 그래프 파일을 egui-snarl 노드 에디터로 보고 고친다. UE의 비헤이비어 트리 에디터 + BT 디버거.
//!
//! ```text
//! guard.bt.ron + guard.bt.layout.ron ──to_snarl──► Snarl<ViewNode> ──(사람이 편집)──► from_snarl ──► 정규형 RON 저장
//!                                                     ▲                                               │
//!                     bt.status (선택 엔티티) ─ 실행 중 노드 강조                     에셋 감시 → 다시 컴파일 (핫 리로드)
//! ```
//!
//! - 문서(그래프 파일)와 레이아웃(노드 위치 사이드카)을 따로 저장한다: 노드를 옮기기만 하면 그래프 파일은 그대로.
//! - 번호 핀(복합 노드의 자식)은 위에서부터 0, 1, 2 .. = 실행 순서. 비어 있는 마지막 칸에 끌어 놓으면 자식이 늘어난다.
//! - 검사(`engine_graph::check`)를 편집할 때마다 다시 돌려 문제를 창 아래에 보여 준다.
//! - 파일 쓰기는 텍스트 에디터와 같은 "파일 편집"이라 명령을 거치지 않는다. 실행 중 상태 조회는 `bt.status` 명령.

use std::collections::{BTreeMap, HashMap, HashSet};

use egui_snarl::ui::{PinInfo, SnarlPin, SnarlViewer};
use egui_snarl::{InPin, InPinId, NodeId, OutPin, OutPinId, Snarl};
use engine_graph::{
    Catalog, DomainSpec, Edge, GraphDoc, Issue, Layout, NodeDoc, NodeSpec, ParamType, PinRef,
    PinSpec,
};
use engine_reflect::{Value, ron};
use engine_ui::egui::{self, Color32, Pos2, Stroke};

/// 뷰의 노드 하나 (문서의 노드 + 화면용 정보).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ViewNode {
    pub id: String,
    pub kind: String,
    pub params: Vec<(String, Value)>,
    pub comment: String,
    /// 번호 핀 칸 수 (연결된 칸 + 빈 칸 하나).
    pub slots: usize,
    /// 카탈로그에 없는 종류일 때의 입력·출력 핀 (문서의 엣지에서 모은 이름).
    /// 이 게임이 등록하지 않은 노드(다른 게임의 태스크 등)의 연결도 보여 주고 저장할 때 그대로 지킨다.
    pub unknown_pins: (Vec<String>, Vec<String>),
}

/// 출력 핀 이름들 (가변 핀은 `0`, `1` .. `slots-1`). 카탈로그에 없는 종류는 문서에서 모은 이름.
pub(crate) fn out_pins(spec: Option<&NodeSpec>, node: &ViewNode) -> Vec<String> {
    match spec {
        Some(spec) => pin_names(&spec.outputs, node.slots),
        None => node.unknown_pins.1.clone(),
    }
}

/// 입력 핀 이름들. 카탈로그에 없는 종류는 문서에서 모은 이름.
pub(crate) fn in_pins(spec: Option<&NodeSpec>, node: &ViewNode) -> Vec<String> {
    match spec {
        Some(spec) => pin_names(&spec.inputs, 1),
        None => node.unknown_pins.0.clone(),
    }
}

fn pin_names(pins: &[PinSpec], slots: usize) -> Vec<String> {
    let mut out = Vec::new();
    for pin in pins {
        if pin.variadic {
            out.extend((0..slots).map(|i| i.to_string()));
        } else {
            out.push(pin.name.clone());
        }
    }
    out
}

fn pin_spec<'a>(spec: Option<&'a NodeSpec>, name: &str, output: bool) -> Option<&'a PinSpec> {
    let spec = spec?;
    if output {
        spec.output_pin(name)
    } else {
        spec.input_pin(name)
    }
}

fn has_variadic(spec: Option<&NodeSpec>) -> bool {
    spec.is_some_and(|s| s.outputs.iter().any(|p| p.variadic))
}

/// 이름을 처음 나온 순서대로 한 번씩.
fn push_unique(names: &mut Vec<String>, name: &str) {
    if !names.iter().any(|n| n == name) {
        names.push(name.to_owned());
    }
}

/// 문서 + 레이아웃 → snarl. 레이아웃에 없는 노드는 자동 배치.
///
/// 두 번째 값은 snarl에 그릴 수 없는 엣지 (아는 종류인데 없는 핀, 문서에 없는 노드) — 버리지 않고
/// [`from_snarl`]에 다시 넘겨 저장 때 그대로 쓴다.
pub(crate) fn to_snarl(
    doc: &GraphDoc,
    layout: &Layout,
    domain: Option<&DomainSpec>,
) -> (Snarl<ViewNode>, Vec<Edge>) {
    let mut layout = layout.clone();
    layout.fill(doc);
    let mut snarl = Snarl::new();
    let mut ids: HashMap<&str, NodeId> = HashMap::new();
    for (id, node) in &doc.nodes {
        let spec = domain.and_then(|d| d.node(&node.kind));
        let used = doc
            .edges
            .iter()
            .filter(|e| e.from.node == *id)
            .filter_map(|e| e.from.index())
            .max();
        let slots = if has_variadic(spec) {
            used.map_or(1, |m| m as usize + 2)
        } else {
            0
        };
        // 모르는 종류: 문서의 엣지가 쓰는 핀 이름을 그대로 핀으로 (정규형 엣지 순서 = 번호 핀 순서)
        let mut unknown_pins = (Vec::new(), Vec::new());
        if spec.is_none() {
            for edge in &doc.edges {
                if edge.to.node == *id {
                    push_unique(&mut unknown_pins.0, &edge.to.pin);
                }
                if edge.from.node == *id {
                    push_unique(&mut unknown_pins.1, &edge.from.pin);
                }
            }
        }
        let [x, y] = layout.nodes.get(id).copied().unwrap_or_default();
        let view = ViewNode {
            id: id.clone(),
            kind: node.kind.clone(),
            params: node.params.clone(),
            comment: node.comment.clone(),
            slots,
            unknown_pins,
        };
        ids.insert(id, snarl.insert_node(Pos2::new(x, y), view));
    }
    let mut unmapped = Vec::new();
    for edge in &doc.edges {
        let (Some(&from), Some(&to)) = (
            ids.get(edge.from.node.as_str()),
            ids.get(edge.to.node.as_str()),
        ) else {
            unmapped.push(edge.clone());
            continue;
        };
        let out_spec = domain.and_then(|d| d.node(&snarl[from].kind));
        let in_spec = domain.and_then(|d| d.node(&snarl[to].kind));
        let output = out_pins(out_spec, &snarl[from])
            .iter()
            .position(|p| *p == edge.from.pin);
        let input = in_pins(in_spec, &snarl[to])
            .iter()
            .position(|p| *p == edge.to.pin);
        if let (Some(output), Some(input)) = (output, input) {
            snarl.connect(OutPinId { node: from, output }, InPinId { node: to, input });
        } else {
            unmapped.push(edge.clone());
        }
    }
    (snarl, unmapped)
}

/// snarl → 문서 (변수·도메인은 `base`에서) + 레이아웃. 번호 핀은 위에서부터 빈칸 없이 0, 1 ..로 다시 매긴다
/// (카탈로그에 있는 가변 핀만 — 모르는 노드의 핀 이름은 그대로).
///
/// `unmapped`([`to_snarl`]이 그리지 못한 엣지)는 그대로 다시 넣는다. 단 `base`에 있던 끝 노드를 사람이 지웠으면 뺀다.
pub(crate) fn from_snarl(
    base: &GraphDoc,
    snarl: &Snarl<ViewNode>,
    unmapped: &[Edge],
    domain: Option<&DomainSpec>,
) -> (GraphDoc, Layout) {
    let mut doc = GraphDoc {
        nodes: BTreeMap::new(),
        edges: Vec::new(),
        ..base.clone()
    };
    let mut layout = Layout::default();
    for (_, pos, node) in snarl.nodes_pos_ids() {
        doc.nodes.insert(
            node.id.clone(),
            NodeDoc {
                kind: node.kind.clone(),
                params: node.params.clone(),
                comment: node.comment.clone(),
            },
        );
        layout.nodes.insert(node.id.clone(), [pos.x, pos.y]);
    }
    let mut wires: Vec<(OutPinId, InPinId)> = snarl.wires().collect();
    wires.sort_by_key(|(o, i)| (o.node.0, o.output, i.node.0, i.input));
    // 노드마다 번호 핀 번호를 다시 매긴다
    let mut renumber: HashMap<(usize, usize), usize> = HashMap::new();
    for (out, _) in &wires {
        let node = &snarl[out.node];
        let spec = domain.and_then(|d| d.node(&node.kind));
        if !has_variadic(spec) {
            continue;
        }
        let names = out_pins(spec, node);
        let Some(name) = names.get(out.output) else {
            continue;
        };
        if name.parse::<u32>().is_ok() && !renumber.contains_key(&(out.node.0, out.output)) {
            let next = renumber.keys().filter(|(n, _)| *n == out.node.0).count();
            renumber.insert((out.node.0, out.output), next);
        }
    }
    for (out, inp) in wires {
        let (from, to) = (&snarl[out.node], &snarl[inp.node]);
        let from_spec = domain.and_then(|d| d.node(&from.kind));
        let to_spec = domain.and_then(|d| d.node(&to.kind));
        let pin = match renumber.get(&(out.node.0, out.output)) {
            Some(n) => n.to_string(),
            None => out_pins(from_spec, from)
                .get(out.output)
                .cloned()
                .unwrap_or_default(),
        };
        let input = in_pins(to_spec, to)
            .get(inp.input)
            .cloned()
            .unwrap_or_default();
        doc.edges.push(Edge::new(
            PinRef::new(&from.id, pin),
            PinRef::new(&to.id, input),
        ));
    }
    // 그리지 못한 엣지: 끝 노드가 지워지지 않았으면 그대로
    let removed = |node: &str| base.nodes.contains_key(node) && !doc.nodes.contains_key(node);
    let kept: Vec<Edge> = unmapped
        .iter()
        .filter(|e| !removed(&e.from.node) && !removed(&e.to.node))
        .cloned()
        .collect();
    doc.edges.extend(kept);
    doc.normalize();
    (doc, layout)
}

/// 실행 중 상태 (`bt.status`에서).
#[derive(Debug, Clone, Default)]
pub(crate) struct Live {
    pub entity: String,
    pub active: HashSet<String>,
    pub results: HashMap<String, String>,
}

fn pin_color(ty: &str) -> Color32 {
    match ty {
        "flow" => Color32::from_rgb(200, 200, 210),
        "float" => Color32::from_rgb(120, 200, 120),
        "bool" => Color32::from_rgb(220, 100, 100),
        _ => Color32::from_rgb(160, 160, 240),
    }
}

fn category_color(category: &str) -> Color32 {
    match category {
        "root" => Color32::from_rgb(70, 70, 80),
        "composite" => Color32::from_rgb(55, 70, 110),
        "decorator" => Color32::from_rgb(95, 60, 110),
        _ => Color32::from_rgb(45, 85, 65),
    }
}

fn result_color(result: &str) -> Option<Color32> {
    match result {
        "running" => Some(Color32::from_rgb(255, 210, 60)),
        "success" => Some(Color32::from_rgb(90, 200, 110)),
        "failure" => Some(Color32::from_rgb(220, 80, 70)),
        "aborted" => Some(Color32::from_rgb(150, 150, 150)),
        _ => None,
    }
}

/// egui-snarl 뷰어: 카탈로그로 핀·매개변수 편집 칸을 만든다.
pub(crate) struct Viewer<'a> {
    pub domain: Option<&'a DomainSpec>,
    pub variables: &'a BTreeMap<String, String>,
    pub live: &'a Live,
    /// 문서가 바뀌었는지 (노드·엣지·매개변수).
    pub changed: bool,
    /// 이번 프레임에 맞출 화면 변환 (처음 열 때·맞춤 버튼).
    pub fit: Option<egui::emath::TSTransform>,
}

impl Viewer<'_> {
    fn spec(&self, kind: &str) -> Option<&NodeSpec> {
        self.domain.and_then(|d| d.node(kind))
    }

    fn unique_id(snarl: &Snarl<ViewNode>, kind: &str) -> String {
        let base: String = kind
            .chars()
            .enumerate()
            .flat_map(|(i, c)| {
                let lower = c.to_lowercase().collect::<Vec<_>>();
                if c.is_uppercase() && i > 0 {
                    vec!['_'].into_iter().chain(lower)
                } else {
                    vec![].into_iter().chain(lower)
                }
            })
            .collect();
        let taken: HashSet<&str> = snarl.nodes().map(|n| n.id.as_str()).collect();
        // 노드 수 + 1개 후보 안에 반드시 빈 이름이 있다
        (1..=taken.len() + 1)
            .map(|n| format!("{base}{n}"))
            .find(|id| !taken.contains(id.as_str()))
            .unwrap_or(base)
    }

    fn param_editor(
        &mut self,
        ui: &mut egui::Ui,
        node: &mut ViewNode,
        spec: &engine_graph::ParamSpec,
    ) {
        let default = ron::from_str(&spec.default).unwrap_or(Value::Unit);
        let current = node
            .params
            .iter()
            .find(|(k, _)| *k == spec.name)
            .map_or(default, |(_, v)| v.clone());
        let mut next = current.clone();
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(&spec.name).small())
                .on_hover_text(&spec.docs);
            match &spec.ty {
                ParamType::Float => {
                    let mut v = number(&current);
                    if ui.add(egui::DragValue::new(&mut v).speed(0.1)).changed() {
                        next = Value::F64(v);
                    }
                }
                ParamType::Int => {
                    #[expect(clippy::cast_possible_truncation, reason = "편집 칸: 작은 정수")]
                    let mut v = number(&current) as i64;
                    if ui.add(egui::DragValue::new(&mut v)).changed() {
                        next = Value::Int(i128::from(v));
                    }
                }
                ParamType::Bool => {
                    let mut v = matches!(current, Value::Bool(true));
                    if ui.checkbox(&mut v, "").changed() {
                        next = Value::Bool(v);
                    }
                }
                ParamType::String => {
                    let mut v = current.as_str().unwrap_or_default().to_owned();
                    if ui
                        .add(egui::TextEdit::singleline(&mut v).desired_width(110.0))
                        .changed()
                    {
                        next = Value::String(v);
                    }
                }
                ParamType::Enum(variants) => {
                    let selected = enum_name(&current);
                    egui::ComboBox::from_id_salt((&node.id, &spec.name))
                        .selected_text(&selected)
                        .show_ui(ui, |ui| {
                            for v in variants {
                                if ui.selectable_label(*v == selected, v).clicked() {
                                    next = Value::String(v.clone());
                                }
                            }
                        });
                }
                ParamType::Key(ty) => {
                    let selected = engine_graph::key_name(&current)
                        .unwrap_or_default()
                        .to_owned();
                    egui::ComboBox::from_id_salt((&node.id, &spec.name))
                        .selected_text(&selected)
                        .show_ui(ui, |ui| {
                            for (name, var_ty) in self.variables {
                                if ty.as_ref().is_none_or(|t| t == var_ty)
                                    && ui
                                        .selectable_label(
                                            *name == selected,
                                            format!("{name}: {var_ty}"),
                                        )
                                        .clicked()
                                {
                                    next = Value::String(name.clone());
                                }
                            }
                        });
                }
                ParamType::Other => {
                    ui.label(ron::to_string(&current));
                }
            }
        });
        if next != current {
            match node.params.iter_mut().find(|(k, _)| *k == spec.name) {
                Some(slot) => slot.1 = next,
                None => node.params.push((spec.name.clone(), next)),
            }
            self.changed = true;
        }
    }
}

fn number(value: &Value) -> f64 {
    #[expect(clippy::cast_precision_loss, reason = "편집 칸: 작은 정수")]
    match value {
        Value::F64(v) => *v,
        Value::F32(v) => f64::from(*v),
        Value::Int(v) => *v as f64,
        _ => 0.0,
    }
}

fn enum_name(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Enum { variant, .. } => variant.clone(),
        other => ron::to_string(other),
    }
}

impl SnarlViewer<ViewNode> for Viewer<'_> {
    fn title(&mut self, node: &ViewNode) -> String {
        format!("{}  ·  {}", node.id, node.kind)
    }

    fn show_header(
        &mut self,
        node: NodeId,
        _inputs: &[InPin],
        _outputs: &[OutPin],
        ui: &mut egui::Ui,
        snarl: &mut Snarl<ViewNode>,
    ) {
        let view = &snarl[node];
        let summary = self
            .spec(&view.kind)
            .map_or_else(String::new, |s| s.summary().to_owned());
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(&view.id).strong());
                ui.label(egui::RichText::new(&view.kind).small().weak());
                if let Some(result) = self.live.results.get(&view.id)
                    && let Some(color) = result_color(result)
                {
                    ui.label(
                        egui::RichText::new(format!("● {result}"))
                            .small()
                            .color(color),
                    );
                }
            });
            if !view.comment.is_empty() {
                ui.label(egui::RichText::new(&view.comment).small().italics());
            }
        })
        .response
        .on_hover_text(summary);
    }

    fn node_frame(
        &mut self,
        default: egui::Frame,
        node: NodeId,
        _inputs: &[InPin],
        _outputs: &[OutPin],
        snarl: &Snarl<ViewNode>,
    ) -> egui::Frame {
        let view = &snarl[node];
        let category = self.spec(&view.kind).map_or("", |s| s.category.as_str());
        let mut frame = default.fill(category_color(category));
        if self.live.active.contains(&view.id) {
            frame = frame.stroke(Stroke::new(3.0, Color32::from_rgb(255, 210, 60)));
        } else if self.spec(&view.kind).is_none() {
            frame = frame.stroke(Stroke::new(2.0, Color32::from_rgb(220, 60, 60)));
        }
        frame
    }

    fn inputs(&mut self, node: &ViewNode) -> usize {
        in_pins(self.spec(&node.kind), node).len()
    }

    fn outputs(&mut self, node: &ViewNode) -> usize {
        out_pins(self.spec(&node.kind), node).len()
    }

    fn show_input(
        &mut self,
        pin: &InPin,
        ui: &mut egui::Ui,
        snarl: &mut Snarl<ViewNode>,
    ) -> impl SnarlPin + 'static {
        let node = &snarl[pin.id.node];
        let spec = self.spec(&node.kind);
        let name = in_pins(spec, node)
            .get(pin.id.input)
            .cloned()
            .unwrap_or_default();
        let ty = pin_spec(spec, &name, false).map_or("any", |p| p.ty.as_str());
        if name != "in" {
            ui.label(egui::RichText::new(&name).small());
        }
        PinInfo::circle().with_fill(pin_color(ty))
    }

    fn show_output(
        &mut self,
        pin: &OutPin,
        ui: &mut egui::Ui,
        snarl: &mut Snarl<ViewNode>,
    ) -> impl SnarlPin + 'static {
        let node = &snarl[pin.id.node];
        let spec = self.spec(&node.kind);
        let names = out_pins(spec, node);
        let name = names.get(pin.id.output).cloned().unwrap_or_default();
        let ty = pin_spec(spec, &name, true).map_or("any", |p| p.ty.as_str());
        let last_slot = has_variadic(spec)
            && name.parse::<u32>().is_ok()
            && pin.id.output + 1 == names.len()
            && pin.remotes.is_empty();
        let label = if last_slot { "+".to_owned() } else { name };
        ui.label(egui::RichText::new(label).small());
        PinInfo::circle().with_fill(pin_color(ty))
    }

    fn has_body(&mut self, node: &ViewNode) -> bool {
        self.spec(&node.kind).is_some_and(|s| !s.params.is_empty())
    }

    fn show_body(
        &mut self,
        node: NodeId,
        _inputs: &[InPin],
        _outputs: &[OutPin],
        ui: &mut egui::Ui,
        snarl: &mut Snarl<ViewNode>,
    ) {
        let Some(spec) = self.spec(&snarl[node].kind).cloned() else {
            return;
        };
        let mut view = snarl[node].clone();
        ui.vertical(|ui| {
            for param in &spec.params {
                self.param_editor(ui, &mut view, param);
            }
        });
        if view != snarl[node] {
            snarl[node] = view;
        }
    }

    fn has_graph_menu(&mut self, _pos: Pos2, _snarl: &mut Snarl<ViewNode>) -> bool {
        self.domain.is_some()
    }

    fn show_graph_menu(&mut self, pos: Pos2, ui: &mut egui::Ui, snarl: &mut Snarl<ViewNode>) {
        let Some(domain) = self.domain else {
            return;
        };
        ui.label("노드 추가");
        let mut categories: BTreeMap<&str, Vec<&NodeSpec>> = BTreeMap::new();
        for spec in domain.nodes.values() {
            categories
                .entry(spec.category.as_str())
                .or_default()
                .push(spec);
        }
        for (category, specs) in categories {
            ui.menu_button(category, |ui| {
                for spec in specs {
                    if ui.button(&spec.name).on_hover_text(&spec.docs).clicked() {
                        let id = Self::unique_id(snarl, &spec.name);
                        let slots = usize::from(has_variadic(Some(spec)));
                        snarl.insert_node(
                            pos,
                            ViewNode {
                                id,
                                kind: spec.name.clone(),
                                params: Vec::new(),
                                comment: String::new(),
                                slots,
                                unknown_pins: (Vec::new(), Vec::new()),
                            },
                        );
                        self.changed = true;
                        ui.close();
                    }
                }
            });
        }
    }

    fn has_node_menu(&mut self, _node: &ViewNode) -> bool {
        true
    }

    fn show_node_menu(
        &mut self,
        node: NodeId,
        _inputs: &[InPin],
        _outputs: &[OutPin],
        ui: &mut egui::Ui,
        snarl: &mut Snarl<ViewNode>,
    ) {
        if ui.button("노드 삭제").clicked() {
            snarl.remove_node(node);
            self.changed = true;
            ui.close();
        }
    }

    fn connect(&mut self, from: &OutPin, to: &InPin, snarl: &mut Snarl<ViewNode>) {
        if from.id.node == to.id.node {
            return;
        }
        let (out_node, in_node) = (snarl[from.id.node].clone(), snarl[to.id.node].clone());
        let (out_spec, in_spec) = (
            self.spec(&out_node.kind).cloned(),
            self.spec(&in_node.kind).cloned(),
        );
        let out_names = out_pins(out_spec.as_ref(), &out_node);
        let out_name = out_names.get(from.id.output).cloned().unwrap_or_default();
        let in_name = in_pins(in_spec.as_ref(), &in_node)
            .get(to.id.input)
            .cloned()
            .unwrap_or_default();
        let a = pin_spec(out_spec.as_ref(), &out_name, true).cloned();
        let b = pin_spec(in_spec.as_ref(), &in_name, false).cloned();
        if let (Some(a), Some(b)) = (&a, &b)
            && a.ty != b.ty
            && a.ty != "any"
            && b.ty != "any"
        {
            return; // 핀 타입이 다르면 연결하지 않는다
        }
        if !b.as_ref().is_some_and(|p| p.multi) {
            snarl.drop_inputs(to.id);
        }
        if !a.as_ref().is_some_and(|p| p.multi) {
            snarl.drop_outputs(from.id);
        }
        snarl.connect(from.id, to.id);
        // 마지막 빈 번호 칸을 쓰면 칸을 하나 늘린다
        if out_name.parse::<u32>().is_ok() && from.id.output + 1 == out_names.len() {
            snarl[from.id.node].slots += 1;
        }
        self.changed = true;
    }

    fn disconnect(&mut self, from: &OutPin, to: &InPin, snarl: &mut Snarl<ViewNode>) {
        snarl.disconnect(from.id, to.id);
        self.changed = true;
    }

    fn drop_outputs(&mut self, pin: &OutPin, snarl: &mut Snarl<ViewNode>) {
        snarl.drop_outputs(pin.id);
        self.changed = true;
    }

    fn drop_inputs(&mut self, pin: &InPin, snarl: &mut Snarl<ViewNode>) {
        snarl.drop_inputs(pin.id);
        self.changed = true;
    }

    fn current_transform(
        &mut self,
        to_global: &mut egui::emath::TSTransform,
        _snarl: &mut Snarl<ViewNode>,
    ) {
        if let Some(fit) = self.fit.take() {
            *to_global = fit;
        }
    }
}

/// 노드 위치 전체가 `rect`에 들어오게 하는 변환 (노드 크기는 대략 230×95로 잡는다).
pub(crate) fn fit_transform(snarl: &Snarl<ViewNode>, rect: egui::Rect) -> egui::emath::TSTransform {
    let mut bounds = egui::Rect::NOTHING;
    for (_, pos, _) in snarl.nodes_pos_ids() {
        bounds = bounds.union(egui::Rect::from_min_size(pos, egui::vec2(230.0, 95.0)));
    }
    if !bounds.is_finite() {
        return egui::emath::TSTransform::from_translation(rect.min.to_vec2());
    }
    let bounds = bounds.expand(30.0);
    let scale = (rect.width() / bounds.width())
        .min(rect.height() / bounds.height())
        .clamp(0.25, 1.0);
    let translation = rect.center().to_vec2() - bounds.center().to_vec2() * scale;
    egui::emath::TSTransform::new(translation, scale)
}

/// 열린 그래프 하나.
pub(crate) struct OpenGraph {
    pub path: String,
    pub base: GraphDoc,
    pub snarl: Snarl<ViewNode>,
    pub issues: Vec<Issue>,
    pub dirty: bool,
    pub layout_dirty: bool,
    pub positions: Vec<(String, [f32; 2])>,
    pub fit_pending: bool,
    pub message: String,
    /// snarl에 그리지 못한 엣지 (저장할 때 그대로 다시 넣는다).
    pub unmapped: Vec<Edge>,
}

impl OpenGraph {
    pub(crate) fn new(path: &str, doc: GraphDoc, layout: &Layout, catalog: &Catalog) -> Self {
        let domain = catalog.domain(&doc.domain);
        let (snarl, unmapped) = to_snarl(&doc, layout, domain);
        let issues = engine_graph::check(&doc, catalog);
        let unknown = doc
            .nodes
            .values()
            .filter(|n| domain.and_then(|d| d.node(&n.kind)).is_none())
            .count();
        let message = if unknown > 0 {
            format!(
                "이 게임에 등록되지 않은 노드 {unknown}개 (빨간 테두리): 연결은 저장할 때 그대로 둡니다"
            )
        } else {
            String::new()
        };
        let mut graph = Self {
            path: path.to_owned(),
            base: doc,
            snarl,
            issues,
            dirty: false,
            layout_dirty: false,
            positions: Vec::new(),
            fit_pending: true,
            message,
            unmapped,
        };
        graph.positions = graph.current_positions();
        graph
    }

    /// 지금 편집 상태의 문서와 레이아웃.
    pub(crate) fn to_doc(&self, domain: Option<&DomainSpec>) -> (GraphDoc, Layout) {
        from_snarl(&self.base, &self.snarl, &self.unmapped, domain)
    }

    pub(crate) fn current_positions(&self) -> Vec<(String, [f32; 2])> {
        self.snarl
            .nodes_pos_ids()
            .map(|(_, p, n)| (n.id.clone(), [p.x, p.y]))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog() -> Catalog {
        let mut c = Catalog::new();
        let mut d = DomainSpec::new("bt", ".bt.ron", "");
        d.variable_types = vec!["Vec2".to_owned()];
        d.add_node(
            NodeSpec::new("Root", "root", "").output(PinSpec::new("child", "flow").required()),
        );
        d.add_node(
            NodeSpec::new("Sequence", "composite", "")
                .input(PinSpec::new("in", "flow"))
                .output(PinSpec::new("children", "flow").variadic()),
        );
        let mut wait = NodeSpec::new("Wait", "task", "").input(PinSpec::new("in", "flow"));
        wait.params.push(engine_graph::ParamSpec {
            name: "seconds".to_owned(),
            ty: ParamType::Float,
            docs: String::new(),
            default: "1.0".to_owned(),
        });
        d.add_node(wait);
        c.domains.insert("bt".to_owned(), d);
        c
    }

    const TEXT: &str = r#"(
    version: 1,
    domain: "bt",
    variables: {
        "goal": Vec2,
    },
    nodes: {
        "a": (kind: "Wait", params: (seconds: 2.0)),
        "b": (kind: "Wait"),
        "c": (kind: "Wait", comment: "셋째"),
        "root": (kind: "Root"),
        "seq": (kind: "Sequence"),
    },
    edges: [
        (from: "root.child", to: "seq.in"),
        (from: "seq.0", to: "a.in"),
        (from: "seq.1", to: "b.in"),
        (from: "seq.2", to: "c.in"),
    ],
)
"#;

    #[test]
    fn round_trip_keeps_text() {
        let catalog = catalog();
        let doc = GraphDoc::parse(TEXT).unwrap_or_default();
        let (snarl, unmapped) = to_snarl(&doc, &Layout::default(), catalog.domain("bt"));
        let seq = snarl
            .nodes_ids_data()
            .find(|(_, n)| n.value.id == "seq")
            .map(|(id, _)| id);
        assert_eq!(seq.map(|id| snarl[id].slots), Some(4), "자식 3 + 빈 칸 1");
        let (back, layout) = from_snarl(&doc, &snarl, &unmapped, catalog.domain("bt"));
        assert_eq!(back.to_ron(), TEXT);
        assert_eq!(layout.nodes.len(), 5);
    }

    #[test]
    fn removing_a_child_renumbers_pins() {
        let catalog = catalog();
        let doc = GraphDoc::parse(TEXT).unwrap_or_default();
        let (mut snarl, unmapped) = to_snarl(&doc, &Layout::default(), catalog.domain("bt"));
        let b = snarl
            .nodes_ids_data()
            .find(|(_, n)| n.value.id == "b")
            .map(|(id, _)| id);
        if let Some(b) = b {
            snarl.remove_node(b);
        }
        let (back, _) = from_snarl(&doc, &snarl, &unmapped, catalog.domain("bt"));
        let edges: Vec<String> = back.edges.iter().map(ToString::to_string).collect();
        assert_eq!(
            edges,
            ["root.child → seq.in", "seq.0 → a.in", "seq.1 → c.in"],
            "빈칸 없이 0, 1"
        );
        assert_eq!(engine_graph::check(&back, &catalog), Vec::new());
    }

    /// 이 게임이 등록하지 않은 노드(`Catch`)·없는 핀이 있어도 열고 저장하면 엣지가 그대로다
    /// (dodge에서 guard.bt.ron을 열고 노드를 옮긴 뒤 저장해도 엣지 3개가 사라지지 않음).
    const FOREIGN: &str = r#"(
    version: 1,
    domain: "bt",
    variables: {
        "goal": Vec2,
    },
    nodes: {
        "a": (kind: "Wait"),
        "c": (kind: "Wait"),
        "catch": (kind: "Catch", params: (radius: 12.0)),
        "inner": (kind: "Wait"),
        "root": (kind: "Root"),
        "seq": (kind: "Sequence"),
    },
    edges: [
        (from: "a.bogus", to: "c.in"),
        (from: "catch.child", to: "inner.in"),
        (from: "root.child", to: "seq.in"),
        (from: "seq.0", to: "a.in"),
        (from: "seq.1", to: "catch.in"),
        (from: "seq.2", to: "c.in"),
    ],
)
"#;

    fn node_id(snarl: &Snarl<ViewNode>, id: &str) -> Option<NodeId> {
        snarl
            .nodes_ids_data()
            .find(|(_, n)| n.value.id == id)
            .map(|(id, _)| id)
    }

    #[test]
    fn unknown_nodes_and_pins_keep_their_edges() {
        let catalog = catalog();
        let doc = GraphDoc::parse(FOREIGN).unwrap_or_default();
        let (mut snarl, unmapped) = to_snarl(&doc, &Layout::default(), catalog.domain("bt"));
        let edges: Vec<String> = unmapped.iter().map(ToString::to_string).collect();
        assert_eq!(
            edges,
            ["a.bogus → c.in"],
            "그릴 수 없는 것은 아는 노드의 없는 핀뿐"
        );
        assert_eq!(snarl.wires().count(), 5, "모르는 노드의 연결도 그린다");
        let (back, _) = from_snarl(&doc, &snarl, &unmapped, catalog.domain("bt"));
        assert_eq!(
            back.to_ron(),
            FOREIGN,
            "노드를 옮기기만 하고 저장해도 그대로"
        );

        // 아는 자식 하나를 지우면 번호는 다시 매기되 모르는 노드 연결은 남는다
        if let Some(a) = node_id(&snarl, "a") {
            snarl.remove_node(a);
        }
        let (back, _) = from_snarl(&doc, &snarl, &unmapped, catalog.domain("bt"));
        let edges: Vec<String> = back.edges.iter().map(ToString::to_string).collect();
        assert_eq!(
            edges,
            [
                "catch.child → inner.in",
                "root.child → seq.in",
                "seq.0 → catch.in",
                "seq.1 → c.in",
            ],
            "지운 노드의 엣지(a.bogus)만 빠진다"
        );
    }
}
