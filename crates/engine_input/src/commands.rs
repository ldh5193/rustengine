//! 합성 입력 명령: AI·테스트·저널 재생이 실제 입력과 같은 큐로 입력을 넣는다.

use engine_command::{Access, Command, CommandContext, CommandError, Json, codes, json};
use engine_ecs::World;
use engine_reflect::Reflect;
use glam::Vec2;

use crate::{
    ActionMap, Actions, Binding, InputEvent, InputQueue, KeyCode, Keys, Mouse, MouseButton,
    MouseButtons, PendingRelease,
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

/// 명령이 마우스 클릭을 합성한다: 커서를 `at`(창 물리 픽셀)으로 옮기고 다음 프레임에 누르고 그다음 프레임에 뗀다.
/// `input.mouse {x, y, button}`과 같은 경로라 게임은 실제 클릭과 구분하지 못한다 (`ui.click`이 쓴다).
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

fn push_press(
    world: &mut World,
    pressed: InputEvent,
    released: InputEvent,
    mode: PressMode,
) -> Result<(), CommandError> {
    let queue = queue_of(world)?;
    match mode {
        PressMode::Tap => {
            // 이미 누른 채인 것(Press·실제 키)에 Tap하면 뗌을 예약하지 않는다 — 누름이 풀리면 안 된다.
            let held = match pressed {
                InputEvent::Key { key, .. } => {
                    world.resource::<Keys>().is_some_and(|k| k.pressed(key))
                }
                InputEvent::MouseButton { button, .. } => world
                    .resource::<MouseButtons>()
                    .is_some_and(|b| b.pressed(button)),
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

/// 키 입력을 넣는다 — 창에서 온 실제 입력과 같은 경로라 게임은 구분하지 못한다. 기본은 한 프레임 누름(Tap).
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

/// 현재 입력 상태: 눌린 키·버튼, 커서, 눌린 액션, 액션 매핑.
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
        let bindings: engine_command::JsonMap =
            world
                .resource::<ActionMap>()
                .map_or_else(engine_command::JsonMap::new, |m| {
                    m.iter()
                        .map(|(name, inputs)| {
                            let inputs: Vec<String> = inputs
                                .iter()
                                .map(|b| match b {
                                    Binding::Key(k) => k.name().to_owned(),
                                    Binding::Mouse(m) => format!("Mouse{m:?}"),
                                })
                                .collect();
                            (name.to_owned(), json!(inputs))
                        })
                        .collect()
                });
        Ok(json!({
            "keys": keys,
            "mouse_buttons": buttons,
            "mouse": { "position": mouse.position.map(|p| [p.x, p.y]), "wheel": mouse.wheel },
            "actions_pressed": actions,
            "bindings": bindings,
        }))
    }
}
