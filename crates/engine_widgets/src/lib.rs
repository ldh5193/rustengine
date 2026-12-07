//! 게임 UI: 씬 엔티티 + `Ui*` 컴포넌트로 된 위젯 트리, 배치·바인딩·버튼 명령·`ui.*` 명령.

mod bind;
mod commands;
mod controls;
mod focus;
pub mod layout;
mod locale;
mod paint;

use std::collections::HashMap;

use engine_app::{App, Plugin, Stage};
use engine_asset::AssetRef;
use engine_command::{CommandAppExt, CommandRegistry, Source};
use engine_ecs::{ChildOf, Component, Entity, Name, World};
use engine_graphics::{Color, NineSlice};
use engine_input::{InputCapture, Mouse, MouseButton, MouseButtons};
use engine_reflect::Reflect;
use engine_scene::{SceneAppExt, SceneKey};
use glam::Vec2;

pub use bind::{Binding, Part, parse as parse_template, parse_binding};
pub use commands::{UiClick, UiFocus, UiHit, UiSet, UiTree, UiType};
pub use controls::{ControlValue, UiDropdown, UiSlider, UiToggle, set_value as set_control_value};
pub use layout::Rect;
pub use locale::{Localization, StringTable};

/// 자식을 어떻게 놓을지.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UiLayout {
    /// 위에서 아래로 쌓기
    #[default]
    Column,
    /// 왼쪽에서 오른쪽으로 쌓기
    Row,
    /// 겹쳐 놓기 (자식마다 anchor·pivot·offset)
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
    /// 부모가 Overlay(루트는 화면)일 때 기준점 (부모 안 비율, 0,0 = 왼쪽 위)
    pub anchor: Vec2,
    /// 기준점에 맞출 내 사각형의 점 (0.5,0.5 = 가운데)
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

/// 배경 상자.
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

/// 글자. `{엔티티:컴포넌트.필드}`는 매 프레임 월드 값으로 채운다.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct UiText {
    /// 글자 (바인딩 `{Player:Player.coins}`, 자릿수 `{..|1}`, 중괄호는 `{{` `}}`)
    pub text: String,
    /// 글자 크기 (픽셀)
    pub size: f32,
    /// 색
    pub color: Color,
    /// 내용 칸 안 가로 정렬 (세로는 가운데)
    pub align: UiAlign,
    /// 노드 너비(정해졌을 때)에 맞춰 줄을 바꾼다
    pub wrap: bool,
    /// 글꼴 (`*.ttf`·`*.otf`, 없으면 기본 + 한글). 없는 글자는 기본 글꼴로
    pub font: Option<AssetRef>,
}

impl Default for UiText {
    fn default() -> Self {
        Self {
            text: String::new(),
            size: 18.0,
            color: Color::WHITE,
            align: UiAlign::Start,
            wrap: false,
            font: None,
        }
    }
}

/// 이미지. 크기가 Auto면 이미지 픽셀 크기.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct UiImage {
    /// 이미지 (PNG)
    pub image: Option<AssetRef>,
    /// 곱할 색
    pub tint: Color,
    /// 9-슬라이스 테두리 (이미지 픽셀, 늘려도 테두리 그대로)
    pub slice: NineSlice,
}

impl Default for UiImage {
    fn default() -> Self {
        Self {
            image: None,
            tint: Color::WHITE,
            slice: NineSlice::default(),
        }
    }
}

/// 누를 수 있는 노드. 누르면 `command`를 실행하고 [`UiState::clicked`]에 남는다.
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
    /// 키보드(방향키·Tab·Enter)·게임패드(십자·스틱·South)로 포커스를 옮겨 누를 수 있다
    pub focusable: bool,
}

impl Default for UiButton {
    fn default() -> Self {
        Self {
            command: String::new(),
            args: String::new(),
            hover: 0.15,
            press: 0.25,
            disabled: false,
            focusable: false,
        }
    }
}

/// 글자 입력 칸. 클릭이나 포커스 이동으로 포커스를 받으면 입력한 글자를 받고, Enter로 확정한다.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct UiTextInput {
    /// 입력된 글자
    pub text: String,
    /// 비었을 때 흐리게 보일 안내
    pub placeholder: String,
    /// 최대 글자 수 (0 = 제한 없음)
    pub max_len: u32,
    /// Enter로 확정하면 실행할 엔진 명령 (비면 실행하지 않음)
    pub command: String,
    /// 명령 인자 (JSON 글자, `{text}`가 입력된 글자로 바뀐다)
    pub args: String,
    /// 글자 크기
    pub size: f32,
    /// 글자 색
    pub color: Color,
}

impl Default for UiTextInput {
    fn default() -> Self {
        Self {
            text: String::new(),
            placeholder: String::new(),
            max_len: 0,
            command: String::new(),
            args: String::new(),
            size: 18.0,
            color: Color::WHITE,
        }
    }
}

/// 스크롤 영역: 자식이 넘치면 이 노드 안으로 잘라 그리고, 마우스 휠로 내린다.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct UiScroll {
    /// 내린 양 (UI 픽셀, 배치가 범위 안으로 맞춘다)
    pub offset: f32,
    /// 휠 한 칸에 움직일 픽셀
    pub speed: f32,
    /// 넘칠 때 오른쪽에 스크롤 막대 (끌어서 내린다)
    pub bar: bool,
}

impl Default for UiScroll {
    fn default() -> Self {
        Self {
            offset: 0.0,
            speed: 40.0,
            bar: true,
        }
    }
}

/// 진행 막대. 비율 = 값 / 최대.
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

/// UI 배율 리소스: 물리 픽셀 = UI 픽셀 × 배율 × 화면 배율. 기본 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UiScale(pub f32);

impl Default for UiScale {
    fn default() -> Self {
        Self(1.0)
    }
}

/// 실제 UI 배율: `UiScale` × 화면 배율 (Retina 창이면 2배).
pub(crate) fn ui_scale(world: &World) -> f32 {
    let user = world.resource::<UiScale>().map_or(1.0, |s| s.0);
    let screen = world
        .resource::<engine_graphics::Viewport>()
        .map_or(1.0, |v| v.scale);
    (user * screen).max(0.01)
}

/// 게임 UI 설정 리소스 (에디터 뷰포트 미리 보기용).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UiSettings {
    /// UI를 놓을 화면 영역 (물리 픽셀). `None`이면 화면 전체
    pub area: Option<Rect>,
    /// 끄면 마우스로 버튼을 누를 수 없다
    pub interactive: bool,
    /// 디자인 모드: 바인딩을 채우지 않고 원문을 보인다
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
    /// 포커스를 받을 수 있는지 (`focusable` 버튼, 글자 입력 칸).
    pub focusable: bool,
    /// 이 사각형 밖은 잘려 보이지 않는다 (스크롤 영역 안).
    pub clip: Option<Rect>,
    /// 커서가 올라오면 게임 마우스 입력을 막는다 (패널·이미지·버튼·입력 위젯·스크롤).
    pub blocks: bool,
    /// 스크롤 영역: (보이는 사각형, 넘친 길이).
    pub scroll: Option<(Rect, f32)>,
}

impl DrawnNode {
    /// 점이 보이는 영역 안에 있는지.
    #[must_use]
    pub fn shows(&self, point: Vec2) -> bool {
        self.rect.contains(point) && self.clip.is_none_or(|c| c.contains(point))
    }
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
    /// 키보드·게임패드 포커스.
    pub focused: Option<Entity>,
    /// 이번 프레임에 Enter로 확정한 글자 입력 칸과 글자.
    pub submitted: Vec<(Entity, String)>,
    /// 이번 프레임에 값이 바뀐 값 위젯 (슬라이더·토글·드롭다운).
    pub changed: Vec<Entity>,
    /// 끌고 있는 슬라이더.
    pub dragging: Option<Entity>,
    /// 끌고 있는 스크롤 막대의 스크롤 영역.
    pub scroll_drag: Option<Entity>,
    /// 펼친 드롭다운 목록.
    pub open: Option<OpenList>,
    /// 지난 프레임 스틱 방향 (한 번 기울일 때 한 칸).
    nav_stick: Vec2,
}

/// 펼친 드롭다운 목록: 드롭다운, 줄 사각형(UI 픽셀), 강조한 줄.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenList {
    /// 드롭다운 엔티티
    pub entity: Entity,
    /// 줄마다 사각형 (그릴 때 채운다)
    pub rows: Vec<Rect>,
    /// 강조한 줄
    pub highlight: usize,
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
            .find(|n| (!button_only || n.button || n.focusable) && n.shows(point))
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
            .register_component::<UiTextInput>()
            .register_component::<UiScroll>()
            .register_component::<UiSlider>()
            .register_component::<UiToggle>()
            .register_component::<UiDropdown>()
            .register_command::<UiSet>()
            .register_command::<commands::LocaleSet>()
            .register_command::<commands::LocaleStatus>()
            .insert_resource(Localization::default())
            .add_systems(Stage::First, locale::load_tables)
            .register_command::<UiFocus>()
            .register_command::<UiType>()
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

/// 입력: 지난 배치로 호버·누름·클릭을 정하고 클릭된 버튼의 명령을 실행한다.
/// 버튼 명령은 저널에 쓰지 않는다 (클릭을 만든 입력이 이미 저널에 있다).
pub fn ui_interact(world: &mut World) {
    let scale = ui_scale(world);
    let cursor = world
        .resource::<Mouse>()
        .and_then(|m| m.position)
        .map(|p| p / scale);
    let (down, up, held) = world
        .resource::<MouseButtons>()
        .map_or((false, false, false), |b| {
            (
                b.just_pressed(MouseButton::Left),
                b.just_released(MouseButton::Left),
                b.pressed(MouseButton::Left),
            )
        });
    let interactive = world.resource::<UiSettings>().is_none_or(|s| s.interactive);
    let Some(state) = world.resource_mut::<UiState>() else {
        return;
    };
    state.clicked.clear();
    state.submitted.clear();
    state.changed.clear();
    if state.nodes.is_empty() || !interactive {
        state.hovered = None;
        state.pressed = None;
        state.dragging = None;
        state.scroll_drag = None;
        state.open = None;
        return;
    }
    if let Some(open) = state.open.as_mut() {
        let row = cursor.and_then(|p| open.rows.iter().position(|r| r.contains(p)));
        if let Some(i) = row {
            open.highlight = i;
        }
        let entity = open.entity;
        if down {
            state.open = None;
            state.pressed = None;
            if let Some(i) = row {
                focus::choose(world, entity, i);
            }
            return;
        }
        focus::navigate(world);
        return;
    }
    let hit = cursor
        .and_then(|p| state.hit(p, true))
        .map(|n| (n.entity, n.focusable));
    state.hovered = hit.map(|(e, _)| e);
    if down {
        let bar = cursor.and_then(|p| focus::scroll_bar_at(state, p));
        if bar.is_some() {
            state.scroll_drag = bar;
        } else {
            state.pressed = state.hovered;
            state.focused = hit.filter(|(_, f)| *f).map(|(e, _)| e);
        }
    }
    let mut clicked = None;
    if up {
        if state.pressed.is_some() && state.pressed == state.hovered {
            clicked = state.hovered;
        }
        state.pressed = None;
        state.dragging = None;
        state.scroll_drag = None;
    }
    let pressed = state.pressed;
    if down && pressed.is_some_and(|e| world.has::<UiSlider>(e)) {
        if let Some(state) = world.resource_mut::<UiState>() {
            state.dragging = pressed;
        }
        clicked = None;
    }
    if held && let Some(p) = cursor {
        focus::drag(world, p);
    }
    focus::scroll(world, cursor);
    let confirmed = focus::navigate(world);
    if clicked.is_some_and(|e| world.has::<UiSlider>(e)) {
        clicked = None;
    }
    let Some(entity) = clicked.or(confirmed) else {
        return;
    };
    if let Some(state) = world.resource_mut::<UiState>() {
        state.clicked.push(entity);
    }
    if !focus::activate_control(world, entity) {
        press_button(world, entity);
    }
}

/// 버튼 명령을 실행하고 결과를 `last_command`에 남긴다.
fn press_button(world: &mut World, entity: Entity) {
    let Some(button) = world.get::<UiButton>(entity).cloned() else {
        return;
    };
    if button.command.is_empty() {
        return;
    }
    let result = run_command(world, &button.command, &button.args);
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

fn run_command(
    world: &mut World,
    command: &str,
    args: &str,
) -> Result<engine_command::Json, String> {
    run_command_in(world, None, command, args)
}

/// 명령을 실행한다. 명령 안에서 부를 때는 레지스트리가 월드 밖에 있으므로 `registry`로 준다.
fn run_command_in(
    world: &mut World,
    registry: Option<&CommandRegistry>,
    command: &str,
    args: &str,
) -> Result<engine_command::Json, String> {
    let args = if args.trim().is_empty() {
        engine_command::json!({})
    } else {
        serde_json::from_str(args).map_err(|e| format!("args JSON: {e}"))?
    };
    let result = if let Some(registry) = registry {
        registry.execute(world, Source::Local, command, &args)
    } else {
        let registry = world
            .remove_resource::<CommandRegistry>()
            .ok_or_else(|| "CommandRegistry 없음".to_owned())?;
        let result = registry.execute(world, Source::Local, command, &args);
        world.insert_resource(registry);
        result
    };
    result.map_err(|e| format!("{} ({})", e.message, e.code))
}

fn label_of(world: &World, entity: Entity) -> String {
    world
        .get::<SceneKey>(entity)
        .map(|k| k.key.clone())
        .or_else(|| world.get::<Name>(entity).map(|n| n.as_str().to_owned()))
        .unwrap_or_else(|| entity.to_string())
}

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
    if !design {
        controls::sync(world, &mut errors);
    }
    let mut gathered = Vec::with_capacity(entities.len());
    for (entity, style) in entities {
        let parent = world
            .get::<ChildOf>(entity)
            .and_then(|c| index.get(&c.parent()).copied());
        let file_order = world.get::<SceneKey>(entity).map_or(u32::MAX, |k| k.order);
        let sort = (style.layer, style.order, file_order, entity);
        let text = gather_text(world, entity, design, &mut errors);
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
    let scale = ui_scale(world);
    let screen = paint::screen_size(world);
    let area = world
        .resource::<UiSettings>()
        .and_then(|s| s.area)
        .unwrap_or(Rect::new(Vec2::ZERO, screen));
    let area = Rect::new(area.min / scale, area.size / scale);
    let drawn = paint::layout_and_paint(world, &gathered, screen / scale, area, scale);
    let cursor = world
        .resource::<Mouse>()
        .and_then(|m| m.position)
        .map(|p| p / scale);
    let keyboard = world
        .resource::<UiState>()
        .and_then(|s| s.focused)
        .is_some_and(|f| world.has::<UiTextInput>(f));
    let interactive = world.resource::<UiSettings>().is_none_or(|s| s.interactive);
    let Some(state) = world.resource_mut::<UiState>() else {
        return;
    };
    state.screen = area.size;
    state.nodes = drawn;
    state.errors = errors;
    let capture = InputCapture {
        pointer: state.dragging.is_some()
            || state.scroll_drag.is_some()
            || state.open.is_some()
            || cursor.is_some_and(|p| state.nodes.iter().any(|n| n.blocks && n.shows(p))),
        keyboard,
    };
    if interactive {
        world.insert_resource(capture);
    }
}

/// 노드의 글자: 글자 입력 칸(커서·안내), 드롭다운(고른 글자), `UiText`(바인딩 채움).
/// 템플릿 글자를 채운다 (디자인 모드면 원문).
pub(crate) fn fill(
    world: &mut World,
    text: &str,
    design: bool,
    errors: &mut Vec<String>,
) -> String {
    if design || !text.contains('{') {
        return text.to_owned();
    }
    match bind::parse(text) {
        Ok(parts) => bind::render(world, &parts, errors),
        Err(e) => {
            errors.push(e);
            text.to_owned()
        }
    }
}

fn gather_text(
    world: &mut World,
    entity: Entity,
    design: bool,
    errors: &mut Vec<String>,
) -> Option<(String, UiText)> {
    let typed = world.get::<UiTextInput>(entity).cloned().map(|input| {
        let focused = world
            .resource::<UiState>()
            .is_some_and(|s| s.focused == Some(entity));
        let empty = input.text.is_empty();
        let shown = match (empty, focused) {
            (true, false) => fill(world, &input.placeholder, design, errors),
            (_, true) => format!("{}|", input.text),
            (false, false) => input.text.clone(),
        };
        let color = if empty && !focused {
            input.color.with_alpha(input.color.a * 0.45)
        } else {
            input.color
        };
        (
            shown,
            UiText {
                text: String::new(),
                size: input.size,
                color,
                align: UiAlign::Start,
                wrap: false,
                font: None,
            },
        )
    });
    let typed = typed.or_else(|| {
        world.get::<UiDropdown>(entity).cloned().map(|d| {
            (
                fill(world, d.current(), design, errors),
                UiText {
                    size: d.size,
                    color: d.color,
                    ..UiText::default()
                },
            )
        })
    });
    typed.or_else(|| {
        world.get::<UiText>(entity).cloned().map(|t| {
            let filled = match bind::parse(&t.text) {
                Ok(_) if design => t.text.clone(),
                Ok(parts) => bind::render(world, &parts, errors),
                Err(e) => {
                    errors.push(format!("{}: {e}", label_of(world, entity)));
                    t.text.clone()
                }
            };
            (filled, t)
        })
    })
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
