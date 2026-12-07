//! 실제 입력을 저널에 녹화하고 `--replay`로 같은 프레임에 다시 넣는다.

use engine_command::{Json, json};
use glam::Vec2;

use crate::{GamepadAxis, GamepadButton, InputEvent, KeyCode, MouseButton};

pub(crate) fn to_json(event: InputEvent) -> Json {
    match event {
        InputEvent::Key { key, pressed } => json!({ "key": key.name(), "down": pressed }),
        InputEvent::MouseButton { button, pressed } => {
            json!({ "button": button.name(), "down": pressed })
        }
        InputEvent::MouseMoved(Some(p)) => json!({ "mouse": [p.x, p.y] }),
        InputEvent::MouseMoved(None) => json!({ "mouse": null }),
        InputEvent::Wheel(amount) => json!({ "wheel": amount }),
        InputEvent::FocusLost => json!({ "focus_lost": true }),
        InputEvent::PadButton {
            pad,
            button,
            pressed,
        } => json!({ "pad": pad, "pad_button": button.name(), "down": pressed }),
        InputEvent::PadAxis { pad, axis, value } => {
            json!({ "pad": pad, "axis": axis.name(), "value": value })
        }
        InputEvent::Text(c) => json!({ "text": c.to_string() }),
        InputEvent::PadConnected { pad, connected } => {
            json!({ "pad": pad, "connected": connected })
        }
        InputEvent::Touch {
            id,
            phase,
            position,
        } => json!({ "touch": id, "phase": format!("{phase:?}"), "at": [position.x, position.y] }),
    }
}

/// JSON 한 칸 → 이벤트. 모르는 모양이면 `None`.
pub(crate) fn from_json(value: &Json) -> Option<InputEvent> {
    let down = value.get("down").and_then(Json::as_bool).unwrap_or(false);
    if let Some(pad) = value
        .get("pad")
        .and_then(Json::as_u64)
        .and_then(|p| u8::try_from(p).ok())
    {
        return pad_from_json(pad, value, down);
    }
    if let Some(id) = value
        .get("touch")
        .and_then(Json::as_u64)
        .and_then(|i| u32::try_from(i).ok())
    {
        let phase = match value.get("phase").and_then(Json::as_str)? {
            "Started" => crate::TouchPhase::Started,
            "Moved" => crate::TouchPhase::Moved,
            "Ended" => crate::TouchPhase::Ended,
            _ => crate::TouchPhase::Cancelled,
        };
        #[expect(clippy::cast_possible_truncation, reason = "녹화한 값이 f32였다")]
        let at = |i: usize| value["at"].get(i).and_then(Json::as_f64).map(|v| v as f32);
        return Some(InputEvent::Touch {
            id,
            phase,
            position: Vec2::new(at(0)?, at(1)?),
        });
    }
    if let Some(key) = value.get("key").and_then(Json::as_str) {
        return Some(InputEvent::Key {
            key: KeyCode::from_name(key)?,
            pressed: down,
        });
    }
    if let Some(button) = value.get("button").and_then(Json::as_str) {
        return Some(InputEvent::MouseButton {
            button: MouseButton::from_name(button)?,
            pressed: down,
        });
    }
    if let Some(mouse) = value.get("mouse") {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "녹화한 값이 f32였다 (f32 → JSON f64 → f32는 같은 값)"
        )]
        let coord = |i: usize| mouse.get(i).and_then(Json::as_f64).map(|v| v as f32);
        return Some(InputEvent::MouseMoved(
            coord(0).zip(coord(1)).map(|(x, y)| Vec2::new(x, y)),
        ));
    }
    if let Some(text) = value.get("text").and_then(Json::as_str) {
        return text.chars().next().map(InputEvent::Text);
    }
    if let Some(wheel) = value.get("wheel").and_then(Json::as_f64) {
        #[expect(clippy::cast_possible_truncation, reason = "위와 같음")]
        return Some(InputEvent::Wheel(wheel as f32));
    }
    value
        .get("focus_lost")
        .is_some()
        .then_some(InputEvent::FocusLost)
}

fn pad_from_json(pad: u8, value: &Json, down: bool) -> Option<InputEvent> {
    if let Some(button) = value.get("pad_button").and_then(Json::as_str) {
        return Some(InputEvent::PadButton {
            pad,
            button: GamepadButton::from_name(button)?,
            pressed: down,
        });
    }
    if let Some(axis) = value.get("axis").and_then(Json::as_str) {
        #[expect(clippy::cast_possible_truncation, reason = "녹화한 값이 f32였다")]
        let v = value.get("value").and_then(Json::as_f64)? as f32;
        return Some(InputEvent::PadAxis {
            pad,
            axis: GamepadAxis::from_name(axis)?,
            value: v,
        });
    }
    let connected = value.get("connected").and_then(Json::as_bool)?;
    Some(InputEvent::PadConnected { pad, connected })
}
