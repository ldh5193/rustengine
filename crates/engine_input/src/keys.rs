//! 키·마우스 버튼 이름 (물리 키 위치 기준).

use engine_reflect::Reflect;

macro_rules! key_codes {
    ($($(#[$doc:meta])* $name:ident),+ $(,)?) => {
        /// 키보드 키 (물리 위치 기준, US 배열 이름).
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
    /// 이름으로 찾는다 (`"Space"` → `Space`).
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

macro_rules! named_enum {
    ($(#[$meta:meta])* $name:ident { $($(#[$doc:meta])* $variant:ident),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
        pub enum $name {
            $($(#[$doc])* $variant,)+
        }

        impl $name {
            /// 모든 값.
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            /// 이름 (`"South"`).
            #[must_use]
            pub fn name(self) -> &'static str {
                match self {
                    $(Self::$variant => stringify!($variant),)+
                }
            }

            /// 이름으로 찾는다.
            #[must_use]
            pub fn from_name(name: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|v| v.name() == name)
            }
        }
    };
}

named_enum!(
    /// 게임패드 버튼 (Xbox 배치 기준 위치 이름: South = A, East = B).
    GamepadButton {
        /// 아래 (Xbox A, PS ×)
        #[default]
        South,
        /// 오른쪽 (Xbox B, PS ○)
        East,
        /// 위 (Xbox Y, PS △)
        North,
        /// 왼쪽 (Xbox X, PS □)
        West,
        /// 왼쪽 범퍼 (LB, L1)
        LeftBumper,
        /// 오른쪽 범퍼 (RB, R1)
        RightBumper,
        /// 왼쪽 트리거 (LT, L2)
        LeftTrigger,
        /// 오른쪽 트리거 (RT, R2)
        RightTrigger,
        /// 선택 (View, Share)
        Select,
        /// 시작 (Menu, Options)
        Start,
        /// 가운데 (Xbox, PS)
        Mode,
        /// 왼쪽 스틱 누름
        LeftStick,
        /// 오른쪽 스틱 누름
        RightStick,
        /// 십자 위
        DPadUp,
        /// 십자 아래
        DPadDown,
        /// 십자 왼쪽
        DPadLeft,
        /// 십자 오른쪽
        DPadRight,
    }
);

named_enum!(
    /// 게임패드 축. 스틱은 -1~1 (오른쪽·위가 +), 트리거는 0~1.
    GamepadAxis {
        /// 왼쪽 스틱 가로
        #[default]
        LeftStickX,
        /// 왼쪽 스틱 세로
        LeftStickY,
        /// 오른쪽 스틱 가로
        RightStickX,
        /// 오른쪽 스틱 세로
        RightStickY,
        /// 왼쪽 트리거
        LeftTrigger,
        /// 오른쪽 트리거
        RightTrigger,
    }
);
