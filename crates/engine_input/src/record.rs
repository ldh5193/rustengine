//! 실제 입력(창에서 온 키보드·마우스)을 저널에 녹화하고, `--replay`로 같은 프레임에 다시 넣는다.
//!
//! 합성 입력(`input.key` 명령)은 명령 자체가 저널에 남으므로 여기서 다시 적지 않는다.
//! 재생 중에는 창에서 오는 실제 입력을 버린다 (녹화와 섞이면 결과가 달라진다).
//!
//! ```text
//! {"frame":212,"input":[{"key":"W","down":true},{"mouse":[640.0,360.0]},{"button":"Left","down":false}]}
//! ```

use engine_command::{Json, json};
use glam::Vec2;

use crate::{InputEvent, KeyCode, MouseButton};

/// 이벤트 → JSON 한 칸.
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
    }
}

/// JSON 한 칸 → 이벤트. 모르는 모양이면 `None`.
pub(crate) fn from_json(value: &Json) -> Option<InputEvent> {
    let down = value.get("down").and_then(Json::as_bool).unwrap_or(false);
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
    if let Some(wheel) = value.get("wheel").and_then(Json::as_f64) {
        #[expect(clippy::cast_possible_truncation, reason = "위와 같음")]
        return Some(InputEvent::Wheel(wheel as f32));
    }
    value
        .get("focus_lost")
        .is_some()
        .then_some(InputEvent::FocusLost)
}
