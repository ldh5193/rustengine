//! 게임패드 장치 읽기 (gilrs) → 입력 큐.

use engine_input::{GamepadAxis, GamepadButton, InputEvent, InputQueue};
use gilrs::{Axis, Button, EventType, Gilrs};

/// 연결된 게임패드를 읽어 입력 큐에 넣는다.
pub(crate) struct GamepadReader {
    gilrs: Gilrs,
}

fn pad_index(id: gilrs::GamepadId) -> u8 {
    u8::try_from(usize::from(id)).unwrap_or(u8::MAX)
}

fn button(button: Button) -> Option<GamepadButton> {
    Some(match button {
        Button::South => GamepadButton::South,
        Button::East => GamepadButton::East,
        Button::North => GamepadButton::North,
        Button::West => GamepadButton::West,
        Button::LeftTrigger => GamepadButton::LeftBumper,
        Button::RightTrigger => GamepadButton::RightBumper,
        Button::LeftTrigger2 => GamepadButton::LeftTrigger,
        Button::RightTrigger2 => GamepadButton::RightTrigger,
        Button::Select => GamepadButton::Select,
        Button::Start => GamepadButton::Start,
        Button::Mode => GamepadButton::Mode,
        Button::LeftThumb => GamepadButton::LeftStick,
        Button::RightThumb => GamepadButton::RightStick,
        Button::DPadUp => GamepadButton::DPadUp,
        Button::DPadDown => GamepadButton::DPadDown,
        Button::DPadLeft => GamepadButton::DPadLeft,
        Button::DPadRight => GamepadButton::DPadRight,
        _ => return None,
    })
}

fn axis(axis: Axis) -> Option<GamepadAxis> {
    Some(match axis {
        Axis::LeftStickX => GamepadAxis::LeftStickX,
        Axis::LeftStickY => GamepadAxis::LeftStickY,
        Axis::RightStickX => GamepadAxis::RightStickX,
        Axis::RightStickY => GamepadAxis::RightStickY,
        _ => return None,
    })
}

impl GamepadReader {
    /// 장치 백엔드를 연다. 실패하면 `None` (게임패드 없이 계속).
    pub(crate) fn open(queue: Option<&InputQueue>) -> Option<Self> {
        let gilrs = match Gilrs::new() {
            Ok(gilrs) => gilrs,
            Err(error) => {
                tracing::warn!(%error, "게임패드 백엔드를 열지 못했습니다");
                return None;
            }
        };
        for (id, pad) in gilrs.gamepads() {
            tracing::info!(pad = pad_index(id), name = pad.name(), "게임패드 연결됨");
            if let Some(queue) = queue {
                queue.push(InputEvent::PadConnected {
                    pad: pad_index(id),
                    connected: true,
                });
            }
        }
        Some(Self { gilrs })
    }

    /// 쌓인 장치 이벤트를 큐로 옮긴다.
    pub(crate) fn poll(&mut self, queue: &InputQueue) {
        while let Some(event) = self.gilrs.next_event() {
            let pad = pad_index(event.id);
            let input = match event.event {
                EventType::ButtonPressed(b, _) => button(b).map(|button| InputEvent::PadButton {
                    pad,
                    button,
                    pressed: true,
                }),
                EventType::ButtonReleased(b, _) => button(b).map(|button| InputEvent::PadButton {
                    pad,
                    button,
                    pressed: false,
                }),
                EventType::ButtonChanged(Button::LeftTrigger2, value, _) => {
                    Some(InputEvent::PadAxis {
                        pad,
                        axis: GamepadAxis::LeftTrigger,
                        value,
                    })
                }
                EventType::ButtonChanged(Button::RightTrigger2, value, _) => {
                    Some(InputEvent::PadAxis {
                        pad,
                        axis: GamepadAxis::RightTrigger,
                        value,
                    })
                }
                EventType::AxisChanged(a, value, _) => {
                    axis(a).map(|axis| InputEvent::PadAxis { pad, axis, value })
                }
                EventType::Connected => {
                    tracing::info!(pad, "게임패드 연결됨");
                    Some(InputEvent::PadConnected {
                        pad,
                        connected: true,
                    })
                }
                EventType::Disconnected => {
                    tracing::info!(pad, "게임패드 끊김");
                    Some(InputEvent::PadConnected {
                        pad,
                        connected: false,
                    })
                }
                _ => None,
            };
            if let Some(input) = input {
                queue.push(input);
            }
        }
    }
}
