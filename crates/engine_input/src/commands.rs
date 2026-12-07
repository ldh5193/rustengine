//! 합성 입력 명령: 실제 입력과 같은 큐로 입력을 넣는다.

use engine_command::{Access, Command, CommandContext, CommandError, Json, codes, json};
use engine_ecs::World;
use engine_reflect::Reflect;
use glam::Vec2;

use crate::{
    ActionMap, Actions, Binding, GamepadAxis, GamepadButton, Gamepads, InputEvent, InputQueue,
    KeyCode, Keys, Mouse, MouseButton, MouseButtons, PendingRelease,
};

/// 누름 방식.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PressMode {
    /// 이번 프레임에 누르고 다음 프레임에 뗀다 (기본)
    #[default]
    Tap,
    /// 누른 채로 둔다 (Release로 뗄 때까지)
    Press,
    /// 뗀다
    Release,
}

fn queue(ctx: &CommandContext<'_>) -> Result<InputQueue, CommandError> {
    queue_of(ctx.world)
}

fn queue_of(world: &World) -> Result<InputQueue, CommandError> {
    world.resource::<InputQueue>().cloned().ok_or_else(|| {
        CommandError::new(codes::INTERNAL, "InputQueue가 없습니다 (InputPlugin 필요)")
    })
}

/// 마우스 클릭을 합성한다: 커서를 `at`(창 물리 픽셀)으로 옮기고 다음 프레임에 누르고 그다음 프레임에 뗀다.
///
/// # Errors
/// `InputPlugin`이 없으면 `INTERNAL`.
pub fn synthesize_click(
    world: &mut World,
    at: Vec2,
    button: MouseButton,
) -> Result<(), CommandError> {
    queue_of(world)?.push_synthetic(InputEvent::MouseMoved(Some(at)));
    push_press(
        world,
        InputEvent::MouseButton {
            button,
            pressed: true,
        },
        InputEvent::MouseButton {
            button,
            pressed: false,
        },
        PressMode::Tap,
    )
}

/// 글자 입력을 합성한다 (제어 문자 제외). 넣은 글자 수를 돌려준다.
///
/// # Errors
/// `InputPlugin`이 없으면 `INTERNAL`.
pub fn synthesize_text(world: &World, text: &str) -> Result<usize, CommandError> {
    let queue = queue_of(world)?;
    let mut count = 0;
    for c in text.chars().filter(|c| !c.is_control()) {
        queue.push_synthetic(InputEvent::Text(c));
        count += 1;
    }
    Ok(count)
}

/// 키를 한 프레임 누른다 (다음 프레임에 뗌).
///
/// # Errors
/// `InputPlugin`이 없으면 `INTERNAL`.
pub fn synthesize_tap(world: &mut World, key: KeyCode) -> Result<(), CommandError> {
    push_press(
        world,
        InputEvent::Key { key, pressed: true },
        InputEvent::Key {
            key,
            pressed: false,
        },
        PressMode::Tap,
    )
}

fn push_press(
    world: &mut World,
    pressed: InputEvent,
    released: InputEvent,
    mode: PressMode,
) -> Result<(), CommandError> {
    let queue = queue_of(world)?;
    match mode {
        PressMode::Tap => {
            // 이미 누른 채인 것에는 뗌을 예약하지 않는다.
            let held = match pressed {
                InputEvent::Key { key, .. } => {
                    world.resource::<Keys>().is_some_and(|k| k.pressed(key))
                }
                InputEvent::MouseButton { button, .. } => world
                    .resource::<MouseButtons>()
                    .is_some_and(|b| b.pressed(button)),
                InputEvent::PadButton { pad, button, .. } => world
                    .resource::<Gamepads>()
                    .and_then(|p| p.get(pad))
                    .is_some_and(|p| p.buttons.pressed(button)),
                _ => false,
            };
            queue.push_synthetic(pressed);
            if !held && let Some(pending) = world.resource_mut::<PendingRelease>() {
                pending.requested.push(released);
            }
        }
        PressMode::Press => queue.push_synthetic(pressed),
        PressMode::Release => queue.push_synthetic(released),
    }
    Ok(())
}

/// 키 입력을 넣는다 (실제 입력과 같은 경로). 기본은 한 프레임 누름(Tap).
#[derive(Reflect, Default)]
pub struct InputKey {
    /// 키 이름 (예: `Space`, `A`, `ArrowLeft`)
    key: KeyCode,
    /// `Tap`(기본), `Press`, `Release`
    mode: Option<PressMode>,
}

impl Command for InputKey {
    const NAME: &'static str = "input.key";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        if self.key == KeyCode::Unknown {
            return Err(CommandError::new(codes::INVALID_ARGS, "key가 필요합니다")
                .hint("cmd.describe {\"name\": \"input.key\"}로 키 이름 목록을 확인하세요"));
        }
        let mode = self.mode.unwrap_or_default();
        push_press(
            ctx.world,
            InputEvent::Key {
                key: self.key,
                pressed: true,
            },
            InputEvent::Key {
                key: self.key,
                pressed: false,
            },
            mode,
        )?;
        Ok(json!({ "key": self.key.name(), "mode": format!("{mode:?}") }))
    }
}

/// 마우스 입력을 넣는다: 커서 이동(`x`,`y`, 창 물리 픽셀), 버튼, 휠.
#[derive(Reflect, Default)]
pub struct InputMouse {
    /// 커서 x (창 왼쪽 기준 픽셀)
    x: Option<f32>,
    /// 커서 y (창 위쪽 기준 픽셀)
    y: Option<f32>,
    /// 누를 버튼 (`Left`, `Right`, `Middle`)
    button: Option<MouseButton>,
    /// 버튼 누름 방식 (기본 `Tap`)
    mode: Option<PressMode>,
    /// 휠 (위로 +)
    wheel: Option<f32>,
}

impl Command for InputMouse {
    const NAME: &'static str = "input.mouse";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let queue = queue(ctx)?;
        if let (Some(x), Some(y)) = (self.x, self.y) {
            queue.push_synthetic(InputEvent::MouseMoved(Some(Vec2::new(x, y))));
        }
        if let Some(wheel) = self.wheel {
            queue.push_synthetic(InputEvent::Wheel(wheel));
        }
        if let Some(button) = self.button {
            push_press(
                ctx.world,
                InputEvent::MouseButton {
                    button,
                    pressed: true,
                },
                InputEvent::MouseButton {
                    button,
                    pressed: false,
                },
                self.mode.unwrap_or_default(),
            )?;
        }
        Ok(json!({ "queued": true }))
    }
}

/// 게임패드 입력을 넣는다: 버튼(`button`, `mode`) 또는 축(`axis`, `value` — 바꿀 때까지 유지). 없는 패드 번호면 연결된 것으로 만든다.
#[derive(Reflect, Default)]
pub struct InputGamepad {
    /// 패드 번호 (기본 0)
    pad: Option<u8>,
    /// 버튼 (`South`·`East`·`Start`·`DPadUp` ..)
    button: Option<GamepadButton>,
    /// 버튼 누름 방식 (기본 `Tap`)
    mode: Option<PressMode>,
    /// 축 (`LeftStickX`·`LeftStickY`·`RightStickX`·`RightStickY`·`LeftTrigger`·`RightTrigger`)
    axis: Option<GamepadAxis>,
    /// 축 값 (스틱 -1~1, 오른쪽·위가 +, 트리거 0~1)
    value: Option<f32>,
    /// `false`면 연결을 끊는다
    connected: Option<bool>,
}

impl Command for InputGamepad {
    const NAME: &'static str = "input.gamepad";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let pad = self.pad.unwrap_or(0);
        let queue = queue(ctx)?;
        queue.push_synthetic(InputEvent::PadConnected {
            pad,
            connected: self.connected.unwrap_or(true),
        });
        if let Some(axis) = self.axis {
            let value = self.value.ok_or_else(|| {
                CommandError::new(codes::INVALID_ARGS, "axis에는 value가 필요합니다")
            })?;
            queue.push_synthetic(InputEvent::PadAxis { pad, axis, value });
        }
        if let Some(button) = self.button {
            push_press(
                ctx.world,
                InputEvent::PadButton {
                    pad,
                    button,
                    pressed: true,
                },
                InputEvent::PadButton {
                    pad,
                    button,
                    pressed: false,
                },
                self.mode.unwrap_or_default(),
            )?;
        }
        Ok(json!({ "pad": pad, "queued": true }))
    }
}

/// 글자를 입력한다 (키보드로 친 것과 같은 경로, 포커스된 UI 글자 칸이 받는다).
#[derive(Reflect, Default)]
pub struct InputText {
    /// 입력할 글자들
    text: String,
}

impl Command for InputText {
    const NAME: &'static str = "input.text";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let count = synthesize_text(ctx.world, &self.text)?;
        Ok(json!({ "chars": count }))
    }
}

fn binding_name(binding: Binding) -> String {
    match binding {
        Binding::Key(k) => k.name().to_owned(),
        Binding::Mouse(m) => format!("Mouse{m:?}"),
        Binding::Pad(b) => format!("Pad{}", b.name()),
        Binding::Axis(a, positive) => {
            format!("Pad{}{}", a.name(), if positive { "+" } else { "-" })
        }
    }
}

/// 현재 입력 상태: 눌린 키·버튼, 커서, 게임패드, 액션 세기, 액션 매핑.
#[derive(Reflect, Default)]
pub struct InputState;

impl Command for InputState {
    const NAME: &'static str = "input.state";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let world = &*ctx.world;
        let mut keys: Vec<&str> = world
            .resource::<Keys>()
            .map_or_else(Vec::new, |k| k.iter_pressed().map(KeyCode::name).collect());
        keys.sort_unstable();
        let buttons: Vec<String> = world.resource::<MouseButtons>().map_or_else(Vec::new, |b| {
            b.iter_pressed().map(|m| format!("{m:?}")).collect()
        });
        let mouse = world.resource::<Mouse>().copied().unwrap_or_default();
        let actions: Vec<&str> = world
            .resource::<Actions>()
            .map_or_else(Vec::new, |a| a.iter_pressed().collect());
        let values: engine_command::JsonMap =
            match (world.resource::<ActionMap>(), world.resource::<Actions>()) {
                (Some(map), Some(a)) => map
                    .iter()
                    .map(|(name, _)| (name.to_owned(), json!(a.value(name))))
                    .filter(|(_, v)| v.as_f64().is_some_and(|v| v > 0.0))
                    .collect(),
                _ => engine_command::JsonMap::new(),
            };
        let pads: Vec<Json> = world.resource::<Gamepads>().map_or_else(Vec::new, |p| {
            p.iter()
                .map(|(index, pad)| {
                    let mut buttons: Vec<&str> = pad
                        .buttons
                        .iter_pressed()
                        .map(GamepadButton::name)
                        .collect();
                    buttons.sort_unstable();
                    let axes: engine_command::JsonMap = GamepadAxis::ALL
                        .iter()
                        .filter(|&&a| pad.axis(a) != 0.0)
                        .map(|&a| (a.name().to_owned(), json!(pad.axis(a))))
                        .collect();
                    json!({ "pad": index, "buttons": buttons, "axes": axes })
                })
                .collect()
        });
        let bindings: engine_command::JsonMap =
            world
                .resource::<ActionMap>()
                .map_or_else(engine_command::JsonMap::new, |m| {
                    m.iter()
                        .map(|(name, inputs)| {
                            let inputs: Vec<String> =
                                inputs.iter().map(|&b| binding_name(b)).collect();
                            (name.to_owned(), json!(inputs))
                        })
                        .collect()
                });
        Ok(json!({
            "keys": keys,
            "mouse_buttons": buttons,
            "mouse": { "position": mouse.position.map(|p| [p.x, p.y]), "wheel": mouse.wheel },
            "actions_pressed": actions,
            "action_values": values,
            "gamepads": pads,
            "touches": world.resource::<crate::Touches>().map(|t| t.active.iter().map(|(id, p)| json!({ "id": id, "at": [p.x, p.y] })).collect::<Vec<_>>()),
            "bindings": bindings,
            "capture": world.resource::<crate::InputCapture>().map(|c| json!({ "pointer": c.pointer, "keyboard": c.keyboard })),
        }))
    }
}

/// 합성 터치: `phase`가 `Tap`(기본)이면 닿고 다음 프레임에 뗀다. `Start`·`Move`·`End`로 나눠 줄 수도 있다. 첫 손가락은 마우스 왼쪽 버튼처럼도 움직인다.
#[derive(Reflect, Default)]
pub struct InputTouch {
    /// x (창 물리 픽셀)
    x: f32,
    /// y
    y: f32,
    /// 손가락 번호 (기본 0)
    id: Option<u32>,
    /// `Tap`, `Start`, `Move`, `End`
    phase: Option<String>,
}

impl Command for InputTouch {
    const NAME: &'static str = "input.touch";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        use crate::TouchPhase;
        let id = self.id.unwrap_or(0);
        let position = Vec2::new(self.x, self.y);
        let phase = self.phase.as_deref().unwrap_or("Tap");
        let touch = |phase| InputEvent::Touch {
            id,
            phase,
            position,
        };
        let queue = queue(ctx)?;
        match phase {
            "Tap" => {
                queue.push_synthetic(touch(TouchPhase::Started));
                if let Some(pending) = ctx.world.resource_mut::<crate::PendingRelease>() {
                    pending.requested.push(touch(TouchPhase::Ended));
                }
            }
            "Start" => queue.push_synthetic(touch(TouchPhase::Started)),
            "Move" => queue.push_synthetic(touch(TouchPhase::Moved)),
            "End" => queue.push_synthetic(touch(TouchPhase::Ended)),
            other => {
                return Err(CommandError::new(
                    codes::INVALID_VALUE,
                    format!("phase `{other}` (Tap·Start·Move·End)"),
                ));
            }
        }
        Ok(
            json!({ "touch": id, "phase": phase, "at": [self.x, self.y], "note": "다음 프레임에 들어간다" }),
        )
    }
}
