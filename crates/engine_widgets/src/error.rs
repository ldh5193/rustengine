//! 위젯 바인딩·값·명령·문자열 표가 실패한 까닭.

use engine_asset::AssetError;
use engine_reflect::{ReflectError, ron};

/// UI 위젯에서 난 실패.
#[derive(Debug, thiserror::Error)]
pub enum UiError {
    /// 닫는 `}`가 없는 바인딩.
    #[error("닫히지 않은 `{{{0}`")]
    Unclosed(String),
    /// `|` 뒤가 숫자가 아니다.
    #[error("`{0}`: `|` 뒤는 소수 자릿수(숫자)")]
    Digits(String),
    /// `엔티티:컴포넌트.필드` 모양이 아니다.
    #[error("`{0}`: `엔티티:컴포넌트.필드` 형식이어야 합니다 (예: `Player:Player.coins`)")]
    BindingFormat(String),
    /// 엔티티나 컴포넌트 이름이 비었다.
    #[error("`{0}`: 엔티티와 컴포넌트 이름이 필요합니다")]
    BindingNames(String),
    /// 바인딩의 엔티티를 찾을 수 없다.
    #[error("`{binding}`: {message}")]
    Entity {
        /// 바인딩 원문.
        binding: String,
        /// 엔티티를 찾지 못한 이유.
        message: String,
    },
    /// 월드에 타입 레지스트리가 없다.
    #[error("TypeRegistry 없음")]
    NoRegistry,
    /// 등록되지 않은 컴포넌트.
    #[error("`{binding}`: 등록되지 않은 컴포넌트 `{component}`")]
    UnknownComponent {
        /// 바인딩 원문.
        binding: String,
        /// 컴포넌트 이름.
        component: String,
    },
    /// 엔티티에 컴포넌트가 없다.
    #[error("`{binding}`: `{entity}`에 `{component}` 컴포넌트가 없습니다")]
    MissingComponent {
        /// 바인딩 원문.
        binding: String,
        /// 엔티티.
        entity: String,
        /// 컴포넌트 이름.
        component: String,
    },
    /// 컴포넌트에 필드가 없다.
    #[error("`{binding}`: 필드 `{field}`가 없습니다")]
    MissingField {
        /// 바인딩 원문.
        binding: String,
        /// 필드 이름.
        field: String,
    },
    /// 묶인 값의 종류가 위젯 값과 다르다.
    #[error("`{0}`: 값 종류가 맞지 않습니다")]
    ValueKind(String),
    /// 바꾼 값을 컴포넌트에 넣을 수 없다.
    #[error("`{binding}`: {source}")]
    Insert {
        /// 바인딩 원문.
        binding: String,
        /// 원인.
        source: ReflectError,
    },
    /// 슬라이더에 수가 아닌 값.
    #[error("슬라이더 값은 수입니다")]
    SliderValue,
    /// 토글에 참·거짓이 아닌 값.
    #[error("토글 값은 true/false입니다")]
    ToggleValue,
    /// 드롭다운에 번호가 아닌 값.
    #[error("드롭다운 값은 번호입니다")]
    DropdownValue,
    /// 드롭다운 목록 밖의 번호.
    #[error("번호 {index}가 목록({count}개) 밖입니다")]
    OutOfRange {
        /// 고른 번호.
        index: u32,
        /// 목록 길이.
        count: usize,
    },
    /// 값 위젯이 아닌 엔티티.
    #[error("값 위젯(UiSlider·UiToggle·UiDropdown)이 아닙니다")]
    NotControl,
    /// 명령 인자가 JSON이 아니다.
    #[error("args JSON: {0}")]
    Args(#[from] serde_json::Error),
    /// 월드에 명령 레지스트리가 없다.
    #[error("CommandRegistry 없음")]
    NoCommands,
    /// 위젯이 부른 명령이 실패했다.
    #[error("{message} ({code})")]
    Command {
        /// 명령의 오류 메시지.
        message: String,
        /// 명령의 오류 코드.
        code: String,
    },
    /// 문자열 표 파일을 읽을 수 없다.
    #[error("{0}")]
    Asset(#[from] AssetError),
    /// 문자열 표 문법 오류.
    #[error("{path}: {source}")]
    TableSyntax {
        /// 표 파일 경로.
        path: String,
        /// 원인.
        source: ron::ParseError,
    },
    /// 문자열 표가 구조체 모양이 아니다.
    #[error("{0}: (locale: .., name: .., strings: {{..}}) 모양이어야 합니다")]
    TableShape(String),
    /// `strings`에 문자열이 아닌 키나 값.
    #[error("{0}: strings는 \"키\": \"글자\"만")]
    TableStrings(String),
    /// 문자열 표에 모르는 항목.
    #[error("{path}: 알 수 없는 항목 `{item}` (locale·name·strings)")]
    TableItem {
        /// 표 파일 경로.
        path: String,
        /// 항목 이름.
        item: String,
    },
    /// 문자열 표에 `locale`이 없다.
    #[error("{0}: locale이 필요합니다")]
    TableLocale(String),
}
