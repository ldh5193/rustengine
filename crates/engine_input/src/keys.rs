//! 키·마우스 버튼 이름. 물리 키 위치 기준 (키보드 배열이 달라도 WASD는 같은 자리).

use engine_reflect::Reflect;

macro_rules! key_codes {
    ($($(#[$doc:meta])* $name:ident),+ $(,)?) => {
        /// 키보드 키 (물리 위치 기준, US 배열 이름). UE 대응: `EKeys`.
        #[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
        pub enum KeyCode {
            /// 알 수 없는 키
            #[default]
            Unknown,
            $($(#[$doc])* $name,)+
        }

        impl KeyCode {
            /// 모든 키 (Unknown 제외).
            pub const ALL: &'static [Self] = &[$(Self::$name),+];

            /// 이름 (`"Space"`).
            #[must_use]
            pub fn name(self) -> &'static str {
                match self {
                    Self::Unknown => "Unknown",
                    $(Self::$name => stringify!($name),)+
                }
            }
        }
    };
}

key_codes!(
    /// A
    A,
    /// B
    B,
    /// C
    C,
    /// D
    D,
    /// E
    E,
    /// F
    F,
    /// G
    G,
    /// H
    H,
    /// I
    I,
    /// J
    J,
    /// K
    K,
    /// L
    L,
    /// M
    M,
    /// N
    N,
    /// O
    O,
    /// P
    P,
    /// Q
    Q,
    /// R
    R,
    /// S
    S,
    /// T
    T,
    /// U
    U,
    /// V
    V,
    /// W
    W,
    /// X
    X,
    /// Y
    Y,
    /// Z
    Z,
    /// 0
    Digit0,
    /// 1
    Digit1,
    /// 2
    Digit2,
    /// 3
    Digit3,
    /// 4
    Digit4,
    /// 5
    Digit5,
    /// 6
    Digit6,
    /// 7
    Digit7,
    /// 8
    Digit8,
    /// 9
    Digit9,
    /// ↑
    ArrowUp,
    /// ↓
    ArrowDown,
    /// ←
    ArrowLeft,
    /// →
    ArrowRight,
    /// 스페이스
    Space,
    /// 엔터
    Enter,
    /// Esc
    Escape,
    /// 탭
    Tab,
    /// 백스페이스
    Backspace,
    /// 왼쪽 Shift
    ShiftLeft,
    /// 오른쪽 Shift
    ShiftRight,
    /// 왼쪽 Ctrl
    ControlLeft,
    /// 오른쪽 Ctrl
    ControlRight,
    /// 왼쪽 Alt
    AltLeft,
    /// 오른쪽 Alt
    AltRight,
    /// 백틱 키 (콘솔 키)
    Backquote,
    /// F1
    F1,
    /// F2
    F2,
    /// F3
    F3,
    /// F4
    F4,
    /// F5
    F5,
    /// F6
    F6,
    /// F7
    F7,
    /// F8
    F8,
    /// F9
    F9,
    /// F10
    F10,
    /// F11
    F11,
    /// F12
    F12,
);

/// 마우스 버튼.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub enum MouseButton {
    /// 왼쪽
    #[default]
    Left,
    /// 오른쪽
    Right,
    /// 가운데 (휠 클릭)
    Middle,
}

impl KeyCode {
    /// 이름으로 찾는다 (`"Space"` → `Space`). 저널 재생용.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|k| k.name() == name)
    }
}

impl MouseButton {
    /// 이름 (`"Left"`).
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Left => "Left",
            Self::Right => "Right",
            Self::Middle => "Middle",
        }
    }

    /// 이름으로 찾는다.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        [Self::Left, Self::Right, Self::Middle]
            .into_iter()
            .find(|b| b.name() == name)
    }
}
