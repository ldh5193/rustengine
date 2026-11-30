//! 입력: 키보드·마우스 상태와 이름 붙은 액션 (UE Enhanced Input의 작은 버전).
//!
//! ```text
//!   창(winit) ─┐
//!              ├─► InputQueue ──(First)──► Keys / MouseButtons / Mouse ──► Actions ──► 게임 시스템
//!  input.key ──┘      (같은 큐)                 원시 입력                    "jump", "move_left"
//!  (AI·저널 재생)
//! ```
//!
//! 실제 입력과 합성 입력(`input.key` 명령)이 **같은 큐, 같은 처리 시점**을 거친다. 게임 코드는 둘을 구분하지 못한다.
//! 둘 다 저널에 남아 `--replay`로 같은 프레임에 다시 들어간다 (합성 입력은 명령으로, 실제 입력은 `input` 줄로 — `record.rs`).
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
//!
//! | rustengine | UE |
//! |---|---|
//! | [`ActionMap`] (액션 이름 → 키) | Input Mapping Context |
//! | [`Actions`] (액션 상태) | Input Action 값 / Triggered |
//! | [`Keys`]·[`MouseButtons`]·[`Mouse`] | `APlayerController::IsInputKeyDown`, `GetMousePosition` |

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

pub use commands::{InputKey, InputMouse, InputState, synthesize_click};
pub use keys::{KeyCode, MouseButton};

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

    /// 누름을 기록한다 (이미 눌려 있으면 `just_pressed`는 바뀌지 않음 — OS 키 반복 무시).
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
}

/// 입력 이벤트 큐 리소스. 창과 명령이 넣고, `First`에서 상태에 반영된다. 다른 스레드에서도 넣을 수 있다.
#[derive(Debug, Clone, Default)]
pub struct InputQueue(Arc<Mutex<Vec<(InputEvent, Origin)>>>);

/// 이벤트가 어디서 왔는지 (녹화 여부를 가른다).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Origin {
    /// 창 (실제 장치) — 저널에 `input` 줄로 녹화
    Device,
    /// 명령 (`input.key` 등) — 명령이 이미 저널에 있다
    Command,
}

impl InputQueue {
    /// 실제 장치(창)에서 온 이벤트를 넣는다. 저널에 녹화된다.
    pub fn push(&self, event: InputEvent) {
        self.push_from(event, Origin::Device);
    }

    /// 합성 입력(명령)을 넣는다. 명령 자체가 저널에 남으므로 녹화하지 않는다.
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

/// `Tap` 입력의 뗌 예약: 누름이 정확히 한 프레임 보이도록 다음 프레임 시작에 뗀다.
#[derive(Debug, Default)]
pub(crate) struct PendingRelease {
    /// 이번 프레임 시작에 적용할 뗌 (지난 프레임에 예약된 것).
    pub next: Vec<InputEvent>,
    /// 이번 프레임에 명령이 예약한 뗌 → 처리 후 `next`로 옮긴다.
    pub requested: Vec<InputEvent>,
}

/// 액션에 묶을 수 있는 입력.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Binding {
    /// 키.
    Key(KeyCode),
    /// 마우스 버튼.
    Mouse(MouseButton),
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
#[derive(Debug, Clone, Default)]
pub struct ActionMap {
    bindings: BTreeMap<String, Vec<Binding>>,
}

impl ActionMap {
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

/// 액션 상태 리소스.
#[derive(Debug, Clone, Default)]
pub struct Actions {
    state: BTreeMap<String, (bool, bool, bool)>,
}

impl Actions {
    fn get(&self, action: &str) -> (bool, bool, bool) {
        self.state.get(action).copied().unwrap_or_default()
    }

    /// 눌려 있는지.
    #[must_use]
    pub fn pressed(&self, action: &str) -> bool {
        self.get(action).0
    }

    /// 이번 프레임에 눌렸는지.
    #[must_use]
    pub fn just_pressed(&self, action: &str) -> bool {
        self.get(action).1
    }

    /// 이번 프레임에 떼어졌는지.
    #[must_use]
    pub fn just_released(&self, action: &str) -> bool {
        self.get(action).2
    }

    /// 두 액션으로 만드는 축: `negative`만 눌리면 -1, `positive`만 눌리면 +1, 둘 다·없음이면 0.
    #[must_use]
    pub fn axis(&self, negative: &str, positive: &str) -> f32 {
        f32::from(i8::from(self.pressed(positive)) - i8::from(self.pressed(negative)))
    }

    /// 눌린 액션 이름들.
    pub fn iter_pressed(&self) -> impl Iterator<Item = &str> {
        self.state
            .iter()
            .filter(|(_, s)| s.0)
            .map(|(k, _)| k.as_str())
    }
}

/// 입력 기능: 리소스를 넣고 `First`에서 큐를 상태에 반영한다. `input.key`·`input.mouse`·`input.state` 명령 등록.
#[derive(Debug, Clone, Copy, Default)]
pub struct InputPlugin;

impl Plugin for InputPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(Keys::default())
            .insert_resource(MouseButtons::default())
            .insert_resource(Mouse::default())
            .insert_resource(InputQueue::default())
            .insert_resource(PendingRelease::default())
            .insert_resource(Actions::default())
            .insert_resource(Scratch::default());
        if !app.world().contains_resource::<ActionMap>() {
            app.insert_resource(ActionMap::default());
        }
        app.add_systems(Stage::First, collect_input)
            .add_systems(Stage::First, update_input)
            .add_systems(Stage::First, update_actions)
            .register_command::<InputKey>()
            .register_command::<InputMouse>()
            .register_command::<InputState>();
    }
}

/// 프레임 사이 재사용 버퍼 (매 프레임 할당 금지).
#[derive(Debug, Default)]
struct Scratch(Vec<(InputEvent, Origin)>);

fn apply(event: InputEvent, keys: &mut Keys, buttons: &mut MouseButtons, mouse: &mut Mouse) {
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
    }
}

/// `First` 맨 앞: 큐를 비워 이번 프레임 이벤트를 정한다.
/// 녹화: 실제 장치 이벤트를 저널에 `input` 줄로. 재생: 실제 장치 이벤트는 버리고 녹화된 이벤트를 넣는다.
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
        // 원래 실행에서 창 이벤트는 프레임 사이에(명령보다 먼저) 들어왔다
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

fn update_input(
    mut pending: ResMut<PendingRelease>,
    scratch: Res<Scratch>,
    mut keys: ResMut<Keys>,
    mut buttons: ResMut<MouseButtons>,
    mut mouse: ResMut<Mouse>,
) {
    keys.clear_just();
    buttons.clear_just();
    mouse.delta = Vec2::ZERO;
    mouse.wheel = 0.0;
    // 지난 프레임에 tap으로 누른 것을 먼저 뗀다 → 누름이 정확히 한 프레임 보인다.
    for event in pending.next.drain(..) {
        apply(event, &mut keys, &mut buttons, &mut mouse);
    }
    for &(event, _) in &scratch.0 {
        apply(event, &mut keys, &mut buttons, &mut mouse);
    }
    let PendingRelease { next, requested } = &mut *pending;
    std::mem::swap(next, requested);
}

fn update_actions(
    map: Res<ActionMap>,
    keys: Res<Keys>,
    buttons: Res<MouseButtons>,
    mut actions: ResMut<Actions>,
) {
    let any = |bindings: &[Binding], f: &dyn Fn(Binding) -> bool| bindings.iter().any(|&b| f(b));
    for (name, bindings) in map.iter() {
        let pressed = any(bindings, &|b| match b {
            Binding::Key(k) => keys.pressed(k),
            Binding::Mouse(m) => buttons.pressed(m),
        });
        let any_just_pressed = any(bindings, &|b| match b {
            Binding::Key(k) => keys.just_pressed(k),
            Binding::Mouse(m) => buttons.just_pressed(m),
        });
        // 경계는 액션 자체의 상태 변화로 본다: 이미 눌린 액션에 묶인 다른 입력을 눌러도 다시 눌린 것이 아니다.
        // 한 프레임 안에 눌렀다 뗀 입력(누름·뗌이 같은 프레임)은 눌림·뗌 둘 다로 보인다.
        let was_pressed = actions.get(name).0;
        let just_pressed = !was_pressed && (pressed || any_just_pressed);
        let just_released = !pressed && (was_pressed || just_pressed);
        if let Some(slot) = actions.state.get_mut(name) {
            *slot = (pressed, just_pressed, just_released);
        } else {
            actions
                .state
                .insert(name.to_owned(), (pressed, just_pressed, just_released));
        }
    }
}

#[cfg(test)]
mod tests;
