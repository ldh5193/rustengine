//! 입력: 키보드·마우스·게임패드 상태와 이름 붙은 액션. 실제 입력과 합성 입력이 같은 큐를 거친다.
//!
//! ```ignore
//! app.insert_resource(ActionMap::default()
//!     .bind("jump", KeyCode::Space)
//!     .bind("move_left", KeyCode::A).bind("move_left", KeyCode::ArrowLeft)
//!     .bind("move_right", KeyCode::D).bind("move_right", KeyCode::ArrowRight));
//!
//! fn control(actions: Res<Actions>, mut q: Query<&mut Velocity, With<Player>>) {
//!     let x = actions.axis("move_left", "move_right");   // -1.0 ~ 1.0
//!     if actions.just_pressed("jump") { /* ... */ }
//! }
//! ```

mod commands;
mod keys;
mod record;

use std::collections::{BTreeMap, HashSet};
use std::hash::Hash;
use std::sync::{Arc, Mutex, PoisonError};

use engine_app::{App, Plugin, Stage};
use engine_command::{CommandAppExt, Journal, Json, Replay};
use engine_ecs::{Res, ResMut, World};
use engine_time::Time;
pub use glam::Vec2;

pub use commands::{
    InputGamepad, InputKey, InputMouse, InputState, InputText, InputTouch, synthesize_click,
    synthesize_tap, synthesize_text,
};
pub use keys::{GamepadAxis, GamepadButton, KeyCode, MouseButton};

/// 누름 상태 집합: 지금 눌린 것, 이번 프레임에 눌린 것, 이번 프레임에 떼어진 것.
#[derive(Debug, Clone)]
pub struct ButtonInput<T: Copy + Eq + Hash> {
    pressed: HashSet<T>,
    just_pressed: HashSet<T>,
    just_released: HashSet<T>,
}

impl<T: Copy + Eq + Hash> Default for ButtonInput<T> {
    fn default() -> Self {
        Self {
            pressed: HashSet::new(),
            just_pressed: HashSet::new(),
            just_released: HashSet::new(),
        }
    }
}

impl<T: Copy + Eq + Hash> ButtonInput<T> {
    /// 눌려 있는지.
    #[must_use]
    pub fn pressed(&self, button: T) -> bool {
        self.pressed.contains(&button)
    }

    /// 이번 프레임에 눌렸는지 (누른 순간 한 프레임만 참).
    #[must_use]
    pub fn just_pressed(&self, button: T) -> bool {
        self.just_pressed.contains(&button)
    }

    /// 이번 프레임에 떼어졌는지.
    #[must_use]
    pub fn just_released(&self, button: T) -> bool {
        self.just_released.contains(&button)
    }

    /// 지금 눌린 것 전부.
    pub fn iter_pressed(&self) -> impl Iterator<Item = T> + '_ {
        self.pressed.iter().copied()
    }

    /// 누름을 기록한다 (이미 눌려 있으면 `just_pressed`는 바뀌지 않는다).
    pub fn press(&mut self, button: T) {
        if self.pressed.insert(button) {
            self.just_pressed.insert(button);
        }
    }

    /// 뗌을 기록한다.
    pub fn release(&mut self, button: T) {
        if self.pressed.remove(&button) {
            self.just_released.insert(button);
        }
    }

    /// 모두 뗀다 (창이 포커스를 잃었을 때).
    pub fn release_all(&mut self) {
        let pressed: Vec<T> = self.pressed.drain().collect();
        self.just_released.extend(pressed);
    }

    /// 프레임 시작: "이번 프레임" 표시를 지운다.
    pub fn clear_just(&mut self) {
        self.just_pressed.clear();
        self.just_released.clear();
    }
}

/// 키보드 상태 리소스.
pub type Keys = ButtonInput<KeyCode>;
/// 마우스 버튼 상태 리소스.
pub type MouseButtons = ButtonInput<MouseButton>;

/// 마우스 위치·움직임 리소스. 좌표는 창의 물리 픽셀, 왼쪽 위가 (0, 0).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Mouse {
    /// 커서 위치. 창 밖이면 `None`.
    pub position: Option<Vec2>,
    /// 이번 프레임에 움직인 양.
    pub delta: Vec2,
    /// 이번 프레임의 휠 (위로 +).
    pub wheel: f32,
}

/// 게임패드 하나의 상태.
#[derive(Debug, Clone, Default)]
pub struct Gamepad {
    /// 버튼.
    pub buttons: ButtonInput<GamepadButton>,
    axes: [f32; 6],
}

fn axis_slot(axis: GamepadAxis) -> usize {
    match axis {
        GamepadAxis::LeftStickX => 0,
        GamepadAxis::LeftStickY => 1,
        GamepadAxis::RightStickX => 2,
        GamepadAxis::RightStickY => 3,
        GamepadAxis::LeftTrigger => 4,
        GamepadAxis::RightTrigger => 5,
    }
}

impl Gamepad {
    /// 축 값 (데드존 적용 전).
    #[must_use]
    pub fn axis(&self, axis: GamepadAxis) -> f32 {
        self.axes[axis_slot(axis)]
    }
}

/// 연결된 게임패드 리소스 (패드 번호 → 상태).
#[derive(Debug, Clone, Default)]
pub struct Gamepads {
    pads: BTreeMap<u8, Gamepad>,
}

impl Gamepads {
    /// 패드 하나.
    #[must_use]
    pub fn get(&self, pad: u8) -> Option<&Gamepad> {
        self.pads.get(&pad)
    }

    /// 연결된 패드들.
    pub fn iter(&self) -> impl Iterator<Item = (u8, &Gamepad)> {
        self.pads.iter().map(|(&k, v)| (k, v))
    }

    /// 어느 패드든 눌려 있는지.
    #[must_use]
    pub fn pressed(&self, button: GamepadButton) -> bool {
        self.pads.values().any(|p| p.buttons.pressed(button))
    }

    /// 어느 패드든 이번 프레임에 눌렸는지.
    #[must_use]
    pub fn just_pressed(&self, button: GamepadButton) -> bool {
        self.pads.values().any(|p| p.buttons.just_pressed(button))
    }

    /// 모든 패드 중 절댓값이 가장 큰 축 값.
    #[must_use]
    pub fn axis(&self, axis: GamepadAxis) -> f32 {
        self.pads
            .values()
            .map(|p| p.axis(axis))
            .fold(0.0, |best, v| if v.abs() > best.abs() { v } else { best })
    }

    fn pad(&mut self, pad: u8) -> &mut Gamepad {
        self.pads.entry(pad).or_default()
    }
}

/// 입력 이벤트 하나.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum InputEvent {
    /// 키 누름·뗌.
    Key {
        /// 키
        key: KeyCode,
        /// 눌렀으면 `true`
        pressed: bool,
    },
    /// 마우스 버튼 누름·뗌.
    MouseButton {
        /// 버튼
        button: MouseButton,
        /// 눌렀으면 `true`
        pressed: bool,
    },
    /// 커서 이동 (`None` = 창 밖으로 나감).
    MouseMoved(Option<Vec2>),
    /// 휠.
    Wheel(f32),
    /// 창이 포커스를 잃음 → 눌린 것 모두 뗌.
    FocusLost,
    /// 게임패드 버튼 누름·뗌.
    PadButton {
        /// 패드 번호
        pad: u8,
        /// 버튼
        button: GamepadButton,
        /// 눌렀으면 `true`
        pressed: bool,
    },
    /// 게임패드 축 값.
    PadAxis {
        /// 패드 번호
        pad: u8,
        /// 축
        axis: GamepadAxis,
        /// 값
        value: f32,
    },
    /// 입력한 글자 하나 (키보드 배열·IME 반영, 제어 문자 제외).
    Text(char),
    /// 터치 (손가락 번호, 단계, 창 물리 픽셀 위치).
    Touch {
        /// 손가락 번호
        id: u32,
        /// 단계
        phase: TouchPhase,
        /// 위치
        position: Vec2,
    },
    /// 게임패드 연결·끊김.
    PadConnected {
        /// 패드 번호
        pad: u8,
        /// 연결됐으면 `true`
        connected: bool,
    },
}

/// 터치 단계.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TouchPhase {
    /// 닿음
    Started,
    /// 움직임
    Moved,
    /// 뗌
    Ended,
    /// 취소 (시스템이 가져감)
    Cancelled,
}

/// 터치 상태 리소스: 닿아 있는 손가락과 이번 프레임에 닿거나 뗀 손가락. 첫 손가락은 마우스 왼쪽 버튼처럼도 움직인다.
#[derive(Debug, Clone, Default)]
pub struct Touches {
    /// 닿아 있는 손가락 → 위치 (창 물리 픽셀)
    pub active: std::collections::BTreeMap<u32, Vec2>,
    /// 이번 프레임에 닿은 손가락
    pub started: Vec<u32>,
    /// 이번 프레임에 뗀 손가락
    pub ended: Vec<u32>,
    /// 마우스처럼 움직이는 손가락
    primary: Option<u32>,
}

impl Touches {
    /// 닿아 있는 손가락 수.
    #[must_use]
    pub fn count(&self) -> usize {
        self.active.len()
    }

    /// 손가락 위치.
    #[must_use]
    pub fn position(&self, id: u32) -> Option<Vec2> {
        self.active.get(&id).copied()
    }
}

/// 게임 UI가 가져간 입력 리소스 (게임 UI가 매 프레임 정한다). 가져간 입력은 액션에 들어가지 않는다.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct InputCapture {
    /// 커서가 UI 위에 있거나 UI를 끄는 중: 마우스 버튼 액션을 막는다
    pub pointer: bool,
    /// 글자 입력 칸에 포커스: 키보드 액션을 막는다
    pub keyboard: bool,
}

/// 이번 프레임에 입력한 글자들 리소스 (UI 글자 입력 칸이 읽는다).
#[derive(Debug, Clone, Default)]
pub struct TextInput {
    /// 입력 순서대로
    pub chars: Vec<char>,
}

/// 입력 이벤트 큐 리소스. 창과 명령이 넣고 `First`에서 상태에 반영된다.
#[derive(Debug, Clone, Default)]
pub struct InputQueue(Arc<Mutex<Vec<(InputEvent, Origin)>>>);

/// 이벤트 출처 (녹화 여부를 가른다).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Origin {
    Device,
    Command,
}

impl InputQueue {
    /// 실제 장치(창)에서 온 이벤트를 넣는다 (저널에 녹화).
    pub fn push(&self, event: InputEvent) {
        self.push_from(event, Origin::Device);
    }

    /// 합성 입력(명령)을 넣는다 (녹화하지 않음).
    pub(crate) fn push_synthetic(&self, event: InputEvent) {
        self.push_from(event, Origin::Command);
    }

    fn push_from(&self, event: InputEvent, origin: Origin) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((event, origin));
    }

    fn drain_into(&self, out: &mut Vec<(InputEvent, Origin)>) {
        out.append(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner));
    }
}

/// `Tap` 입력의 뗌 예약.
#[derive(Debug, Default)]
pub(crate) struct PendingRelease {
    pub next: Vec<InputEvent>,
    pub requested: Vec<InputEvent>,
}

/// 액션에 묶을 수 있는 입력.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Binding {
    /// 키.
    Key(KeyCode),
    /// 마우스 버튼.
    Mouse(MouseButton),
    /// 게임패드 버튼 (어느 패드든).
    Pad(GamepadButton),
    /// 게임패드 축의 한쪽 방향 (`true` = + 방향).
    Axis(GamepadAxis, bool),
}

impl From<GamepadButton> for Binding {
    fn from(button: GamepadButton) -> Self {
        Self::Pad(button)
    }
}

impl GamepadAxis {
    /// 이 축의 + 방향 바인딩 (스틱 오른쪽·위, 트리거 당김).
    #[must_use]
    pub fn positive(self) -> Binding {
        Binding::Axis(self, true)
    }

    /// 이 축의 - 방향 바인딩 (스틱 왼쪽·아래).
    #[must_use]
    pub fn negative(self) -> Binding {
        Binding::Axis(self, false)
    }
}

impl From<KeyCode> for Binding {
    fn from(key: KeyCode) -> Self {
        Self::Key(key)
    }
}

impl From<MouseButton> for Binding {
    fn from(button: MouseButton) -> Self {
        Self::Mouse(button)
    }
}

/// 액션 이름 → 입력 목록 (하나라도 눌리면 액션이 눌린 것).
#[derive(Debug, Clone)]
pub struct ActionMap {
    bindings: BTreeMap<String, Vec<Binding>>,
    deadzone: f32,
}

impl Default for ActionMap {
    fn default() -> Self {
        Self {
            bindings: BTreeMap::new(),
            deadzone: 0.2,
        }
    }
}

impl ActionMap {
    /// 축 데드존 (기본 0.2): 이 값 아래는 0, 위는 0~1로 다시 늘린다.
    #[must_use]
    pub fn deadzone(mut self, deadzone: f32) -> Self {
        self.deadzone = deadzone.clamp(0.0, 0.95);
        self
    }

    /// 묶은 입력 하나의 세기 (0~1).
    fn strength(&self, binding: Binding, input: &InputView<'_>) -> f32 {
        let on = |b: bool| if b { 1.0 } else { 0.0 };
        match binding {
            Binding::Key(k) => on(!input.capture.keyboard && input.keys.pressed(k)),
            Binding::Mouse(m) => on(!input.capture.pointer && input.buttons.pressed(m)),
            Binding::Pad(b) => on(input.pads.pressed(b)),
            Binding::Axis(axis, positive) => {
                let raw = input.pads.axis(axis);
                let along = if positive { raw } else { -raw };
                ((along - self.deadzone) / (1.0 - self.deadzone)).clamp(0.0, 1.0)
            }
        }
    }

    /// 입력을 액션에 묶는다. 같은 액션에 여러 입력을 묶을 수 있다.
    #[must_use]
    pub fn bind(mut self, action: &str, input: impl Into<Binding>) -> Self {
        self.bindings
            .entry(action.to_owned())
            .or_default()
            .push(input.into());
        self
    }

    /// 액션 목록과 묶인 입력.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &[Binding])> {
        self.bindings
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_slice()))
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct ActionState {
    pressed: bool,
    just_pressed: bool,
    just_released: bool,
    value: f32,
}

/// 액션 상태 리소스.
#[derive(Debug, Clone, Default)]
pub struct Actions {
    state: BTreeMap<String, ActionState>,
}

impl Actions {
    fn get(&self, action: &str) -> ActionState {
        self.state.get(action).copied().unwrap_or_default()
    }

    /// 눌려 있는지 (축은 세기 0.5 이상).
    #[must_use]
    pub fn pressed(&self, action: &str) -> bool {
        self.get(action).pressed
    }

    /// 이번 프레임에 눌렸는지.
    #[must_use]
    pub fn just_pressed(&self, action: &str) -> bool {
        self.get(action).just_pressed
    }

    /// 이번 프레임에 떼어졌는지.
    #[must_use]
    pub fn just_released(&self, action: &str) -> bool {
        self.get(action).just_released
    }

    /// 세기 0~1: 키·버튼은 0 또는 1, 축은 데드존 뒤 아날로그 값.
    #[must_use]
    pub fn value(&self, action: &str) -> f32 {
        self.get(action).value
    }

    /// 두 액션으로 만드는 축 -1~1 (`positive` 세기 - `negative` 세기). 키는 -1·0·1, 스틱은 아날로그.
    #[must_use]
    pub fn axis(&self, negative: &str, positive: &str) -> f32 {
        self.value(positive) - self.value(negative)
    }

    /// 네 액션으로 만드는 2D 방향 (길이 ≤ 1, 키 대각선도 1).
    #[must_use]
    pub fn vector(&self, left: &str, right: &str, down: &str, up: &str) -> Vec2 {
        let v = Vec2::new(self.axis(left, right), self.axis(down, up));
        if v.length_squared() > 1.0 {
            v.normalize()
        } else {
            v
        }
    }

    /// 눌린 액션 이름들.
    pub fn iter_pressed(&self) -> impl Iterator<Item = &str> {
        self.state
            .iter()
            .filter(|(_, s)| s.pressed)
            .map(|(k, _)| k.as_str())
    }
}

struct InputView<'a> {
    keys: &'a Keys,
    buttons: &'a MouseButtons,
    pads: &'a Gamepads,
    capture: InputCapture,
}

/// 입력 기능: 리소스와 `input.*` 명령을 등록하고 `First`에서 큐를 상태에 반영한다.
#[derive(Debug, Clone, Copy, Default)]
pub struct InputPlugin;

impl Plugin for InputPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(Keys::default())
            .insert_resource(MouseButtons::default())
            .insert_resource(Mouse::default())
            .insert_resource(Gamepads::default())
            .insert_resource(TextInput::default())
            .insert_resource(Touches::default())
            .insert_resource(InputCapture::default())
            .insert_resource(InputQueue::default())
            .insert_resource(PendingRelease::default())
            .insert_resource(Actions::default())
            .insert_resource(Scratch::default());
        if !app.world().contains_resource::<ActionMap>() {
            app.insert_resource(ActionMap::default());
        }
        app.add_systems(Stage::First, collect_input)
            .add_systems(Stage::First, begin_input_frame)
            .add_systems(Stage::First, apply_input_events)
            .add_systems(Stage::First, update_actions)
            .register_command::<InputKey>()
            .register_command::<InputMouse>()
            .register_command::<InputGamepad>()
            .register_command::<InputText>()
            .register_command::<InputTouch>()
            .register_command::<InputState>();
    }
}

#[derive(Debug, Default)]
struct Scratch(Vec<(InputEvent, Origin)>);

struct InputMut<'a> {
    touches: &'a mut Touches,
    text: &'a mut TextInput,
    keys: &'a mut Keys,
    buttons: &'a mut MouseButtons,
    mouse: &'a mut Mouse,
    pads: &'a mut Gamepads,
}

fn apply(event: InputEvent, input: &mut InputMut<'_>) {
    let InputMut {
        touches,
        text,
        keys,
        buttons,
        mouse,
        pads,
    } = input;
    match event {
        InputEvent::Key { key, pressed: true } => keys.press(key),
        InputEvent::Key {
            key,
            pressed: false,
        } => keys.release(key),
        InputEvent::MouseButton {
            button,
            pressed: true,
        } => buttons.press(button),
        InputEvent::MouseButton {
            button,
            pressed: false,
        } => buttons.release(button),
        InputEvent::MouseMoved(position) => {
            if let (Some(old), Some(new)) = (mouse.position, position) {
                mouse.delta += new - old;
            }
            mouse.position = position;
        }
        InputEvent::Wheel(amount) => mouse.wheel += amount,
        InputEvent::FocusLost => {
            keys.release_all();
            buttons.release_all();
        }
        InputEvent::PadButton {
            pad,
            button,
            pressed,
        } => {
            let buttons = &mut pads.pad(pad).buttons;
            if pressed {
                buttons.press(button);
            } else {
                buttons.release(button);
            }
        }
        InputEvent::Text(c) => text.chars.push(c),
        InputEvent::Touch {
            id,
            phase,
            position,
        } => match phase {
            TouchPhase::Started => {
                touches.active.insert(id, position);
                touches.started.push(id);
                if touches.primary.is_none() {
                    touches.primary = Some(id);
                    mouse.position = Some(position);
                    buttons.press(MouseButton::Left);
                }
            }
            TouchPhase::Moved => {
                touches.active.insert(id, position);
                if touches.primary == Some(id) {
                    if let Some(old) = mouse.position {
                        mouse.delta += position - old;
                    }
                    mouse.position = Some(position);
                }
            }
            TouchPhase::Ended | TouchPhase::Cancelled => {
                touches.active.remove(&id);
                touches.ended.push(id);
                if touches.primary == Some(id) {
                    touches.primary = None;
                    buttons.release(MouseButton::Left);
                }
            }
        },
        InputEvent::PadAxis { pad, axis, value } => {
            pads.pad(pad).axes[axis_slot(axis)] = value.clamp(-1.0, 1.0);
        }
        InputEvent::PadConnected {
            pad,
            connected: true,
        } => {
            pads.pad(pad);
        }
        InputEvent::PadConnected {
            pad,
            connected: false,
        } => {
            pads.pads.remove(&pad);
        }
    }
}

/// 큐를 비워 이번 프레임 이벤트를 정한다 (녹화·재생 처리 포함).
fn collect_input(world: &mut World) {
    let frame = world.resource::<Time>().map_or(0, Time::frame);
    let (Some(queue), Some(mut scratch)) = (
        world.resource::<InputQueue>().cloned(),
        world.remove_resource::<Scratch>(),
    ) else {
        return;
    };
    let events = &mut scratch.0;
    events.clear();
    queue.drain_into(events);
    if let Some(replay) = world
        .resource_mut::<Replay>()
        .filter(|r| frame <= r.last_frame())
    {
        let recorded = replay.take_data(frame, "input");
        events.retain(|(_, origin)| *origin == Origin::Command);
        let replayed = recorded
            .as_ref()
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
            .filter_map(record::from_json)
            .map(|e| (e, Origin::Device));
        let mut merged: Vec<(InputEvent, Origin)> = replayed.collect();
        merged.append(events);
        *events = merged;
    } else if events.iter().any(|(_, o)| *o == Origin::Device)
        && let Some(journal) = world.resource_mut::<Journal>()
    {
        let list: Vec<Json> = events
            .iter()
            .filter(|(_, o)| *o == Origin::Device)
            .map(|(e, _)| record::to_json(*e))
            .collect();
        journal.record_data(frame, "input", &Json::Array(list));
    }
    world.insert_resource(scratch);
}

/// 지난 프레임의 순간 상태를 지우고, 이번 프레임에 떼기로 예약된 입력을 적용한다.
fn begin_input_frame(
    mut pending: ResMut<PendingRelease>,
    mut keys: ResMut<Keys>,
    mut buttons: ResMut<MouseButtons>,
    mut mouse: ResMut<Mouse>,
    mut pads: ResMut<Gamepads>,
    mut text: ResMut<TextInput>,
    mut touches: ResMut<Touches>,
) {
    text.chars.clear();
    touches.started.clear();
    touches.ended.clear();
    keys.clear_just();
    buttons.clear_just();
    for pad in pads.pads.values_mut() {
        pad.buttons.clear_just();
    }
    mouse.delta = Vec2::ZERO;
    mouse.wheel = 0.0;
    let mut input = InputMut {
        touches: &mut touches,
        text: &mut text,
        keys: &mut keys,
        buttons: &mut buttons,
        mouse: &mut mouse,
        pads: &mut pads,
    };
    for event in pending.next.drain(..) {
        apply(event, &mut input);
    }
    let PendingRelease { next, requested } = &mut *pending;
    std::mem::swap(next, requested);
}

/// 이번 프레임에 들어온 입력 이벤트를 장치 상태에 적용한다 (`begin_input_frame` 뒤).
fn apply_input_events(
    scratch: Res<Scratch>,
    mut keys: ResMut<Keys>,
    mut buttons: ResMut<MouseButtons>,
    mut mouse: ResMut<Mouse>,
    mut pads: ResMut<Gamepads>,
    mut text: ResMut<TextInput>,
    mut touches: ResMut<Touches>,
) {
    let mut input = InputMut {
        touches: &mut touches,
        text: &mut text,
        keys: &mut keys,
        buttons: &mut buttons,
        mouse: &mut mouse,
        pads: &mut pads,
    };
    for &(event, _) in &scratch.0 {
        apply(event, &mut input);
    }
}

/// 액션이 눌린 것으로 치는 세기.
const PRESS_THRESHOLD: f32 = 0.5;

fn update_actions(
    map: Res<ActionMap>,
    keys: Res<Keys>,
    buttons: Res<MouseButtons>,
    pads: Res<Gamepads>,
    capture: Res<InputCapture>,
    mut actions: ResMut<Actions>,
) {
    let view = InputView {
        keys: &keys,
        buttons: &buttons,
        pads: &pads,
        capture: *capture,
    };
    for (name, bindings) in map.iter() {
        let value = bindings
            .iter()
            .map(|&b| map.strength(b, &view))
            .fold(0.0_f32, f32::max);
        let pressed = value >= PRESS_THRESHOLD;
        let any_just_pressed = bindings.iter().any(|&b| match b {
            Binding::Key(k) => !capture.keyboard && keys.just_pressed(k),
            Binding::Mouse(m) => !capture.pointer && buttons.just_pressed(m),
            Binding::Pad(p) => pads.just_pressed(p),
            Binding::Axis(..) => false,
        });
        // 이미 눌린 액션에 묶인 다른 입력을 눌러도 다시 눌린 것이 아니다.
        let was_pressed = actions.get(name).pressed;
        let just_pressed = !was_pressed && (pressed || any_just_pressed);
        let state = ActionState {
            pressed,
            just_pressed,
            just_released: !pressed && (was_pressed || just_pressed),
            value,
        };
        if let Some(slot) = actions.state.get_mut(name) {
            *slot = state;
        } else {
            actions.state.insert(name.to_owned(), state);
        }
    }
}

#[cfg(test)]
mod tests;
