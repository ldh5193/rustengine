//! 게임 UI (M16, 계획 `docs/plans/game-ui.md`) — UE UMG에 해당. 위젯 트리 = 씬 엔티티 + `Ui*` 컴포넌트.
//!
//! ```text
//! 씬/프리팹 ─► UiNode(배치)·UiPanel·UiText·UiImage·UiButton·UiProgress (부모-자식 = 위젯 트리)
//!   Update 맨 앞  ui_interact  마우스 → 지난 프레임 사각형으로 호버·누름·클릭 → UiButton.command 실행
//!   PostUpdate   ui_layout    바인딩 채우기 → 글자 측정(egui 글꼴) → 배치 → (화면이 있으면) 그리기 → GameUiFrame
//!   Render       engine_render `ui_game` 패스가 메인 텍스처에 그림 → 스크린숏에 찍힘
//! ```
//!
//! | 이 엔진 | UE 대응 |
//! |---|---|
//! | [`UiNode`] `layout: Column/Row/Overlay`, `grow` | Vertical/Horizontal Box, Overlay, Slot의 Fill |
//! | [`UiNode`] `anchor`·`pivot`·`offset` | Canvas Panel 슬롯의 Anchors·Alignment·Position |
//! | [`UiPanel`] / [`UiImage`] | Border / Image |
//! | [`UiText`] `"동전 {Player:Player.coins}"` | Text Block + 속성 바인딩 |
//! | [`UiProgress`] `bind` | Progress Bar Percent 바인딩 |
//! | [`UiButton`] `command` | Button `OnClicked` (여기서는 엔진 명령 — AI도 같은 명령을 부른다) |
//! | `ui.tree` / `ui.hit` / `ui.click` | Widget Reflector / 히트 테스트 / 자동화 테스트의 클릭 |
//!
//! 헤드리스(화면 없음)에서도 배치·바인딩·클릭이 돈다 — 시나리오 테스트와 AI 조사용. 삼각형은 화면이 있을 때만 만든다.

mod bind;
mod commands;
pub mod layout;
mod paint;

use std::collections::HashMap;

use engine_app::{App, Plugin, Stage};
use engine_asset::AssetRef;
use engine_command::{CommandAppExt, CommandRegistry, Source};
use engine_ecs::{ChildOf, Component, Entity, Name, World};
use engine_graphics::Color;
use engine_input::{Mouse, MouseButton, MouseButtons};
use engine_reflect::Reflect;
use engine_scene::{SceneAppExt, SceneKey};
use glam::Vec2;

pub use bind::{Binding, Part, parse as parse_template, parse_binding};
pub use commands::{UiClick, UiHit, UiTree};
pub use layout::Rect;

/// 자식을 어떻게 놓을지.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UiLayout {
    /// 위에서 아래로 쌓기 (Vertical Box)
    #[default]
    Column,
    /// 왼쪽에서 오른쪽으로 쌓기 (Horizontal Box)
    Row,
    /// 겹쳐 놓기: 자식마다 anchor·pivot·offset (Overlay·Canvas Panel)
    Overlay,
}

/// 크기 지정.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub enum UiSize {
    /// 내용(글자·이미지·자식)에 맞춤
    #[default]
    Auto,
    /// 픽셀
    Px(f32),
    /// 부모 내용 크기의 백분율 (루트는 화면)
    Percent(f32),
}

/// 정렬 (`align` = 교차축, `justify` = 쌓는 방향).
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UiAlign {
    /// 앞(왼쪽·위)
    #[default]
    Start,
    /// 가운데
    Center,
    /// 끝(오른쪽·아래)
    End,
    /// 교차축을 채움 (`align`에서만, 크기가 Auto인 자식)
    Stretch,
}

/// 안쪽 여백 (픽셀).
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct UiEdges {
    /// 왼쪽
    pub left: f32,
    /// 위
    pub top: f32,
    /// 오른쪽
    pub right: f32,
    /// 아래
    pub bottom: f32,
}

impl UiEdges {
    /// 네 변이 같은 여백.
    #[must_use]
    pub const fn all(v: f32) -> Self {
        Self {
            left: v,
            top: v,
            right: v,
            bottom: v,
        }
    }

    /// 좌우 `x`, 위아래 `y`.
    #[must_use]
    pub const fn xy(x: f32, y: f32) -> Self {
        Self {
            left: x,
            top: y,
            right: x,
            bottom: y,
        }
    }
}

/// UI 노드 (위젯 하나의 배치). 이것이 있는 엔티티만 UI로 그린다. 부모도 `UiNode`면 부모 안에, 아니면 화면에 놓인다.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct UiNode {
    /// 자식 배치 방식
    pub layout: UiLayout,
    /// 너비
    pub width: UiSize,
    /// 높이
    pub height: UiSize,
    /// 안쪽 여백
    pub padding: UiEdges,
    /// 자식 사이 간격 (Column·Row)
    pub gap: f32,
    /// 자식 교차축 정렬
    pub align: UiAlign,
    /// 자식 쌓는 방향 정렬 (남는 공간이 있고 grow가 없을 때)
    pub justify: UiAlign,
    /// 부모가 Column·Row일 때 남는 공간을 나눠 갖는 비율 (0 = 안 늘어남)
    pub grow: f32,
    /// 부모가 Overlay(루트는 화면)일 때 기준점: 부모 안 비율 (0,0 = 왼쪽 위, 1,1 = 오른쪽 아래)
    pub anchor: Vec2,
    /// 내 사각형의 어느 점을 기준점에 맞출지 (0,0 = 왼쪽 위, 0.5,0.5 = 가운데)
    pub pivot: Vec2,
    /// 기준점에서 더 옮길 픽셀 (오른쪽·아래가 +)
    pub offset: Vec2,
    /// 형제 사이 순서 (작은 것이 먼저, 같으면 씬 파일 순서)
    pub order: i32,
    /// 루트끼리 그리는 순서 (큰 것이 위)
    pub layer: i32,
    /// 끄면 자식까지 그리지 않고 배치에서도 빠진다
    pub visible: bool,
}

impl Default for UiNode {
    fn default() -> Self {
        Self {
            layout: UiLayout::Column,
            width: UiSize::Auto,
            height: UiSize::Auto,
            padding: UiEdges::default(),
            gap: 0.0,
            align: UiAlign::Start,
            justify: UiAlign::Start,
            grow: 0.0,
            anchor: Vec2::ZERO,
            pivot: Vec2::ZERO,
            offset: Vec2::ZERO,
            order: 0,
            layer: 0,
            visible: true,
        }
    }
}

/// 배경 상자 (UMG Border).
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct UiPanel {
    /// 채울 색 (선형, a = 불투명도)
    pub color: Color,
    /// 모서리 둥글기 (픽셀)
    pub radius: f32,
    /// 테두리 두께 (픽셀, 0 = 없음)
    pub border: f32,
    /// 테두리 색
    pub border_color: Color,
}

impl Default for UiPanel {
    fn default() -> Self {
        Self {
            color: Color::rgba(0.0, 0.0, 0.0, 0.6),
            radius: 0.0,
            border: 0.0,
            border_color: Color::WHITE,
        }
    }
}

/// 글자 (UMG Text Block). `{엔티티:컴포넌트.필드}`는 매 프레임 월드 값으로 채운다.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct UiText {
    /// 글자 (바인딩 `{Player:Player.coins}`, 실수 자릿수 `{..|1}`, 중괄호 글자는 `{{` `}}`)
    pub text: String,
    /// 글자 크기 (픽셀)
    pub size: f32,
    /// 색
    pub color: Color,
    /// 내용 칸 안 가로 정렬 (세로는 가운데)
    pub align: UiAlign,
}

impl Default for UiText {
    fn default() -> Self {
        Self {
            text: String::new(),
            size: 18.0,
            color: Color::WHITE,
            align: UiAlign::Start,
        }
    }
}

/// 이미지 (UMG Image). 크기가 Auto면 이미지 픽셀 크기.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct UiImage {
    /// 이미지 (PNG)
    pub image: Option<AssetRef>,
    /// 곱할 색
    pub tint: Color,
}

impl Default for UiImage {
    fn default() -> Self {
        Self {
            image: None,
            tint: Color::WHITE,
        }
    }
}

/// 누를 수 있는 노드 (UMG Button). 누르면 `command`(엔진 명령)를 실행하고 [`UiState::clicked`]에 남는다.
/// 같은 노드의 `UiPanel` 색이 올려 두면 밝아지고 누르면 어두워진다.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct UiButton {
    /// 누르면 실행할 엔진 명령 (예: `dodge.reset`). 비면 실행하지 않음
    pub command: String,
    /// 명령 인자 (JSON 객체 글자, 비면 `{}`)
    pub args: String,
    /// 올려 두었을 때 밝기 (0 = 그대로, 1 = 흰색)
    pub hover: f32,
    /// 누르고 있을 때 어둡기 (0 = 그대로, 1 = 검정)
    pub press: f32,
    /// 끄면 누를 수 없고 흐리게 보인다
    pub disabled: bool,
}

impl Default for UiButton {
    fn default() -> Self {
        Self {
            command: String::new(),
            args: String::new(),
            hover: 0.15,
            press: 0.25,
            disabled: false,
        }
    }
}

/// 진행 막대 (UMG Progress Bar). 비율 = 값 / 최대.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct UiProgress {
    /// 값 (`bind`가 비었을 때)
    pub value: f32,
    /// 값 바인딩 (`엔티티:컴포넌트.필드`, 예: `Player:Health.current`)
    pub bind: String,
    /// 최대 (`max_bind`가 비었을 때)
    pub max: f32,
    /// 최대 바인딩
    pub max_bind: String,
    /// 채운 부분 색
    pub fill: Color,
    /// 바탕 색
    pub background: Color,
}

impl Default for UiProgress {
    fn default() -> Self {
        Self {
            value: 0.0,
            bind: String::new(),
            max: 1.0,
            max_bind: String::new(),
            fill: Color::rgba(0.2, 0.8, 0.3, 1.0),
            background: Color::rgba(0.0, 0.0, 0.0, 0.5),
        }
    }
}

/// UI 배율 리소스: 화면 물리 픽셀 = UI 픽셀 × 배율 (UMG DPI Scale). 기본 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UiScale(pub f32);

impl Default for UiScale {
    fn default() -> Self {
        Self(1.0)
    }
}

/// 게임 UI 설정 리소스. 에디터처럼 화면 일부(뷰포트)에 게임 화면을 보여 주는 곳이 쓴다 (UMG 디자이너).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UiSettings {
    /// UI를 놓을 화면 영역 (물리 픽셀). `None`이면 화면 전체
    pub area: Option<Rect>,
    /// 끄면 마우스로 버튼을 누를 수 없다 (호버·클릭·명령 실행 없음, `ui.click`도 클릭되지 않음)
    pub interactive: bool,
    /// 디자인 모드: 바인딩을 채우지 않고 `{Player:Player.coins}` 원문을 보인다 (게임 값이 없는 에디터)
    pub design: bool,
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            area: None,
            interactive: true,
            design: false,
        }
    }
}

/// 이번 프레임에 그린 노드 하나 (`ui.tree`·히트 테스트용).
#[derive(Debug, Clone, PartialEq)]
pub struct DrawnNode {
    /// 엔티티.
    pub entity: Entity,
    /// 씬 키, 없으면 이름, 없으면 ID.
    pub label: String,
    /// 부모 UI 노드.
    pub parent: Option<Entity>,
    /// 화면 사각형 (UI 픽셀).
    pub rect: Rect,
    /// 채운 글자 (`UiText`).
    pub text: Option<String>,
    /// 진행 막대 비율 0~1.
    pub progress: Option<f32>,
    /// 누를 수 있는지 (`UiButton`, 꺼지지 않음).
    pub button: bool,
}

/// UI 상태 리소스: 지난 배치 결과와 입력 상태. 게임 코드는 `clicked`를 읽는다.
#[derive(Debug, Clone, Default)]
pub struct UiState {
    /// UI 화면 크기 (UI 픽셀).
    pub screen: Vec2,
    /// 그린 노드 (그리는 순서 = 뒤가 위).
    pub nodes: Vec<DrawnNode>,
    /// 커서 아래 버튼.
    pub hovered: Option<Entity>,
    /// 누르고 있는 버튼.
    pub pressed: Option<Entity>,
    /// 이번 프레임에 클릭된 버튼 (`Update`부터 읽을 수 있다).
    pub clicked: Vec<Entity>,
    /// 이번 배치에서 난 바인딩 오류.
    pub errors: Vec<String>,
    /// 마지막 버튼 명령 결과 (`"hud/reset → dodge.reset: ok"` 또는 오류).
    pub last_command: Option<String>,
}

impl UiState {
    /// 이 엔티티가 이번 프레임에 클릭됐는지.
    #[must_use]
    pub fn was_clicked(&self, entity: Entity) -> bool {
        self.clicked.contains(&entity)
    }

    /// 점 위에서 가장 위에 있는 노드 (`button_only`면 누를 수 있는 것만).
    #[must_use]
    pub fn hit(&self, point: Vec2, button_only: bool) -> Option<&DrawnNode> {
        self.nodes
            .iter()
            .rev()
            .find(|n| (!button_only || n.button) && n.rect.contains(point))
    }

    /// 엔티티의 노드.
    #[must_use]
    pub fn node(&self, entity: Entity) -> Option<&DrawnNode> {
        self.nodes.iter().find(|n| n.entity == entity)
    }
}

/// 게임 UI 기능. `DefaultPlugins`가 넣는다 (`ui` 기능).
#[derive(Debug, Clone, Copy, Default)]
pub struct WidgetsPlugin;

impl Plugin for WidgetsPlugin {
    fn build(&self, app: &mut App) {
        app.register_component::<UiNode>()
            .register_component::<UiPanel>()
            .register_component::<UiText>()
            .register_component::<UiImage>()
            .register_component::<UiButton>()
            .register_component::<UiProgress>()
            .register_command::<UiTree>()
            .register_command::<UiHit>()
            .register_command::<UiClick>()
            .insert_resource(UiState::default())
            .insert_resource(UiScale::default())
            .insert_resource(UiSettings::default())
            .insert_resource(paint::GameUi::default())
            .add_systems(Stage::Update, ui_interact)
            .add_systems(Stage::PostUpdate, ui_layout);
    }
}

/// 입력: 지난 프레임 배치로 호버·누름·클릭을 정하고, 클릭된 버튼의 명령을 실행한다.
///
/// 누름과 뗌이 같은 버튼 위일 때만 클릭이다 (UMG 기본 `ClickMethod`). 버튼이 실행한 명령은 저널에 쓰지 않는다 —
/// 클릭을 만든 입력(실제 마우스 `input` 줄 또는 `ui.click` 명령)이 이미 저널에 있어 재생 때 다시 클릭된다.
pub fn ui_interact(world: &mut World) {
    let scale = world.resource::<UiScale>().map_or(1.0, |s| s.0.max(0.01));
    let cursor = world
        .resource::<Mouse>()
        .and_then(|m| m.position)
        .map(|p| p / scale);
    let (down, up) = world
        .resource::<MouseButtons>()
        .map_or((false, false), |b| {
            (
                b.just_pressed(MouseButton::Left),
                b.just_released(MouseButton::Left),
            )
        });
    let interactive = world.resource::<UiSettings>().is_none_or(|s| s.interactive);
    let Some(state) = world.resource_mut::<UiState>() else {
        return;
    };
    state.clicked.clear();
    if state.nodes.is_empty() || !interactive {
        state.hovered = None;
        state.pressed = None;
        return;
    }
    let hit = cursor.and_then(|p| state.hit(p, true)).map(|n| n.entity);
    state.hovered = hit;
    if down {
        state.pressed = hit;
    }
    let mut clicked = None;
    if up {
        if state.pressed.is_some() && state.pressed == hit {
            clicked = hit;
        }
        state.pressed = None;
    }
    let Some(entity) = clicked else {
        return;
    };
    state.clicked.push(entity);
    let Some(button) = world.get::<UiButton>(entity).cloned() else {
        return;
    };
    if button.command.is_empty() {
        return;
    }
    let result = run_button_command(world, &button);
    let label = label_of(world, entity);
    let summary = match result {
        Ok(_) => {
            tracing::info!(button = %label, command = %button.command, "UI 버튼 명령");
            format!("{label} → {}: ok", button.command)
        }
        Err(error) => {
            tracing::warn!(button = %label, command = %button.command, %error, "UI 버튼 명령 실패");
            format!("{label} → {}: {error}", button.command)
        }
    };
    if let Some(state) = world.resource_mut::<UiState>() {
        state.last_command = Some(summary);
    }
}

fn run_button_command(
    world: &mut World,
    button: &UiButton,
) -> Result<engine_command::Json, String> {
    let args = if button.args.trim().is_empty() {
        engine_command::json!({})
    } else {
        serde_json::from_str(&button.args).map_err(|e| format!("args JSON: {e}"))?
    };
    let registry = world
        .remove_resource::<CommandRegistry>()
        .ok_or_else(|| "CommandRegistry 없음".to_owned())?;
    let result = registry.execute(world, Source::Local, &button.command, &args);
    world.insert_resource(registry);
    result.map_err(|e| format!("{} ({})", e.message, e.code))
}

/// 씬 키 → 이름 → ID.
fn label_of(world: &World, entity: Entity) -> String {
    world
        .get::<SceneKey>(entity)
        .map(|k| k.key.clone())
        .or_else(|| world.get::<Name>(entity).map(|n| n.as_str().to_owned()))
        .unwrap_or_else(|| entity.to_string())
}

/// 한 노드의 이번 프레임 입력 (배치 전).
struct Gathered {
    entity: Entity,
    parent: Option<usize>,
    style: UiNode,
    sort: (i32, i32, u32, Entity),
    text: Option<(String, UiText)>,
    progress: Option<f32>,
}

/// 바인딩 → 측정 → 배치 → 그리기.
pub fn ui_layout(world: &mut World) {
    let mut entities: Vec<(Entity, UiNode)> = world
        .query::<(Entity, &UiNode)>()
        .map(|(e, n)| (e, n.clone()))
        .collect();
    if entities.is_empty() {
        if let Some(state) = world.resource_mut::<UiState>()
            && !state.nodes.is_empty()
        {
            state.nodes.clear();
        }
        return;
    }
    entities.sort_by_key(|(e, _)| *e);
    let index: HashMap<Entity, usize> = entities
        .iter()
        .enumerate()
        .map(|(i, (e, _))| (*e, i))
        .collect();
    let design = world.resource::<UiSettings>().is_some_and(|s| s.design);
    let mut errors = Vec::new();
    let mut gathered = Vec::with_capacity(entities.len());
    for (entity, style) in entities {
        let parent = world
            .get::<ChildOf>(entity)
            .and_then(|c| index.get(&c.parent()).copied());
        let file_order = world.get::<SceneKey>(entity).map_or(u32::MAX, |k| k.order);
        let sort = (style.layer, style.order, file_order, entity);
        let text = world.get::<UiText>(entity).cloned().map(|t| {
            let filled = match bind::parse(&t.text) {
                Ok(_) if design => t.text.clone(),
                Ok(parts) => bind::render(world, &parts, &mut errors),
                Err(e) => {
                    errors.push(format!("{}: {e}", label_of(world, entity)));
                    t.text.clone()
                }
            };
            (filled, t)
        });
        let progress = world.get::<UiProgress>(entity).cloned().map(|p| {
            if design {
                (p.value / p.max.max(f32::EPSILON)).clamp(0.0, 1.0)
            } else {
                progress_ratio(world, &p, &mut errors)
            }
        });
        gathered.push(Gathered {
            entity,
            parent,
            style,
            sort,
            text,
            progress,
        });
    }
    let scale = world.resource::<UiScale>().map_or(1.0, |s| s.0.max(0.01));
    let screen = paint::screen_size(world);
    let area = world
        .resource::<UiSettings>()
        .and_then(|s| s.area)
        .unwrap_or(Rect::new(Vec2::ZERO, screen));
    let area = Rect::new(area.min / scale, area.size / scale);
    let drawn = paint::layout_and_paint(world, &gathered, screen / scale, area, scale);
    if let Some(state) = world.resource_mut::<UiState>() {
        state.screen = area.size;
        state.nodes = drawn;
        state.errors = errors;
    }
}

fn progress_ratio(world: &mut World, p: &UiProgress, errors: &mut Vec<String>) -> f32 {
    let mut read = |bind: &str, fallback: f32| -> f64 {
        if bind.trim().is_empty() {
            return f64::from(fallback);
        }
        match bind::parse_binding(bind).and_then(|b| bind::read(world, &b)) {
            Ok(v) => bind::number(&v).unwrap_or_else(|| {
                errors.push(format!("`{bind}`: 수가 아닙니다"));
                0.0
            }),
            Err(e) => {
                errors.push(e);
                0.0
            }
        }
    };
    let value = read(&p.bind, p.value);
    let max = read(&p.max_bind, p.max);
    if max <= 0.0 {
        return 0.0;
    }
    #[expect(clippy::cast_possible_truncation, reason = "0~1 비율")]
    let ratio = (value / max).clamp(0.0, 1.0) as f32;
    ratio
}
