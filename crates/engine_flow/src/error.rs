//! 씬 바꾸기·저장 슬롯이 실패한 까닭.

use std::path::{Path, PathBuf};

use engine_reflect::ReflectError;
use engine_scene::{SceneError, SceneFileError};

/// 씬 흐름과 저장 슬롯에서 난 실패.
#[derive(Debug, thiserror::Error)]
pub enum FlowError {
    /// 다른 씬으로 바꾸는 중에 온 요청.
    #[error("이미 씬을 바꾸는 중이라 {0}를 건너뜁니다")]
    Busy(String),
    /// 파일을 읽거나 쓸 수 없다.
    #[error("{}: {source}", path.display())]
    File {
        /// 파일 경로.
        path: PathBuf,
        /// 운영체제가 알려 준 원인.
        source: std::io::Error,
    },
    /// 월드에 타입 레지스트리가 없다.
    #[error("TypeRegistry가 없습니다")]
    NoRegistry,
    /// 씬이나 저장 문서가 잘못됐다.
    #[error("{at}: {source}")]
    Scene {
        /// 씬 경로나 슬롯 이름.
        at: String,
        /// 씬 오류.
        source: Box<SceneError>,
    },
    /// 씬 파일을 더할 수 없다.
    #[error("{0}")]
    SceneFile(#[from] SceneFileError),
    /// 저장한 엔티티를 만들 수 없다.
    #[error("{0}")]
    Spawn(Box<SceneError>),
    /// 슬롯 이름에 쓸 수 없는 글자.
    #[error("슬롯 이름은 글자·숫자·`_`·`-`만 (`{0}`)")]
    SlotName(String),
    /// 게임보다 새 버전의 저장 파일.
    #[error("{slot}: 더 새 버전({version}) 저장입니다 (게임은 {current})")]
    NewerSave {
        /// 슬롯 이름.
        slot: String,
        /// 파일 버전.
        version: u32,
        /// 게임 버전.
        current: u32,
    },
    /// 옛 버전을 고치는 함수가 실패했다.
    #[error("{slot}: 버전 {from} → {to}: {message}")]
    Migration {
        /// 슬롯 이름.
        slot: String,
        /// 고치기 전 버전.
        from: u32,
        /// 고친 뒤 버전.
        to: u32,
        /// 함수가 돌려준 원인.
        message: String,
    },
    /// 저장한 값이 컴포넌트 타입과 맞지 않는다.
    #[error("{entity}.{component}: {source}")]
    Component {
        /// 엔티티의 씬 키.
        entity: String,
        /// 컴포넌트 이름.
        component: String,
        /// 원인.
        source: ReflectError,
    },
}

impl From<SceneError> for FlowError {
    fn from(error: SceneError) -> Self {
        Self::Spawn(Box::new(error))
    }
}

impl FlowError {
    pub(crate) fn file(path: &Path, source: std::io::Error) -> Self {
        Self::File {
            path: path.to_owned(),
            source,
        }
    }

    pub(crate) fn scene(at: &str, source: SceneError) -> Self {
        Self::Scene {
            at: at.to_owned(),
            source: Box::new(source),
        }
    }
}
