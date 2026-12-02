//! 입력: 키보드·마우스 상태와 이름 붙은 액션. 실제 입력과 합성 입력이 같은 큐를 거친다.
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

/// 입력 기능: 리소스와 `input.*` 명령을 등록하고 `First`에서 큐를 상태에 반영한다.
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
        // 이미 눌린 액션에 묶인 다른 입력을 눌러도 다시 눌린 것이 아니다.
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
