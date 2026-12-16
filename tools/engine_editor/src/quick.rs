//! 빠른 열기: 엔티티·에셋·에디터 동작을 이름 일부로 찾아 바로 간다.

use crate::actions::{Action, display_name};
use crate::doc::EditorDoc;
use crate::viewport::ViewMode;

/// 한 번에 보여 주는 결과 수.
pub const MAX_RESULTS: usize = 30;

/// 찾은 것의 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuickKind {
    /// 씬의 엔티티.
    Entity,
    /// 에셋 파일.
    Asset,
    /// 에디터 동작.
    Command,
}

impl QuickKind {
    /// 결과 줄 앞에 붙는 이름.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Entity => "엔티티",
            Self::Asset => "에셋",
            Self::Command => "동작",
        }
    }

    /// 명령 결과에 쓰는 이름.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Entity => "entity",
            Self::Asset => "asset",
            Self::Command => "command",
        }
    }
}

/// 찾은 것 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickItem {
    /// 종류.
    pub kind: QuickKind,
    /// 보이는 이름.
    pub label: String,
    /// 엔티티 키, 에셋 경로, 또는 동작 이름.
    pub target: String,
}

/// 빠른 열기에서 고를 수 있는 에디터 동작 (이름, 하는 일).
fn commands() -> Vec<(&'static str, Action)> {
    let guarded = |action: Action| Action::Guarded(Box::new(action));
    vec![
        ("저장", Action::Save(None)),
        ("새 씬", guarded(Action::New)),
        ("되돌리기", Action::Undo),
        ("다시 하기", Action::Redo),
        ("Play", Action::Play),
        ("Stop", Action::Stop),
        ("멈춤 · 계속", Action::TogglePause),
        ("코드 반영", Action::Reload),
        ("2D 보기", Action::SetMode(ViewMode::TwoD)),
        ("3D 보기", Action::SetMode(ViewMode::ThreeD)),
        ("선택한 것에 카메라 맞추기", Action::FrameSelected),
        ("선택한 것 복제", Action::DuplicateSelected),
        ("선택한 것 지우기", Action::DeleteSelected),
        (
            "배포 묶음 만들기 (개발용)",
            Action::Package {
                ship: false,
                debug: true,
            },
        ),
        (
            "배포 묶음 만들기 (출시용)",
            Action::Package {
                ship: true,
                debug: false,
            },
        ),
        ("외부 편집기로 프로젝트 열기", Action::OpenExternal(None, 1)),
        ("끝내기", guarded(Action::Quit)),
    ]
}

/// `query`의 글자가 `text`에 순서대로 들어 있으면 점수 (작을수록 좋다): 이어진 부분 문자열이 먼저, 앞쪽일수록 먼저.
#[must_use]
pub fn score(text: &str, query: &str) -> Option<usize> {
    let text = text.to_lowercase();
    let query = query.to_lowercase();
    if query.is_empty() {
        return Some(text.chars().count());
    }
    if let Some(at) = text.find(&query) {
        let name_start = text.rfind('/').map_or(0, |i| i + 1);
        let in_name = usize::from(at < name_start);
        return Some(in_name * 100 + at.saturating_sub(name_start) + text.chars().count() / 8);
    }
    let mut wanted = query.chars().peekable();
    let mut gaps = 0;
    for c in text.chars() {
        match wanted.peek() {
            Some(w) if *w == c => {
                wanted.next();
            }
            Some(_) => gaps += 1,
            None => break,
        }
    }
    wanted.peek().is_none().then_some(1000 + gaps)
}

/// 빠른 열기가 찾는 파일 경로: 색인의 에셋과 씬·프리팹 (겹치는 것은 한 번).
#[must_use]
pub fn files<'a>(assets: impl Iterator<Item = &'a str>, scenes: &'a [String]) -> Vec<String> {
    let mut paths: Vec<String> = assets
        .chain(scenes.iter().map(String::as_str))
        .map(str::to_owned)
        .collect();
    paths.sort();
    paths.dedup();
    paths
}

/// 엔티티·파일 경로·동작에서 `query`에 맞는 것을 좋은 순서로.
#[must_use]
pub fn search(doc: &EditorDoc, paths: &[String], query: &str) -> Vec<QuickItem> {
    let query = query.trim();
    let entities = doc.shown().entities.iter().map(|e| {
        let name = display_name(e);
        let label = if name == e.key {
            name
        } else {
            format!("{name}  ({})", e.key)
        };
        (QuickKind::Entity, label, e.key.clone())
    });
    let files = paths
        .iter()
        .map(|path| (QuickKind::Asset, path.clone(), path.clone()));
    let actions = commands()
        .into_iter()
        .map(|(name, _)| (QuickKind::Command, name.to_owned(), name.to_owned()));
    let mut found: Vec<(usize, QuickItem)> = entities
        .chain(files)
        .chain(actions)
        .filter_map(|(kind, label, target)| {
            score(&label, query).map(|s| {
                (
                    s,
                    QuickItem {
                        kind,
                        label,
                        target,
                    },
                )
            })
        })
        .collect();
    found.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.label.cmp(&b.1.label)));
    found.truncate(MAX_RESULTS);
    found.into_iter().map(|(_, item)| item).collect()
}

/// 고른 것으로 가는 동작들: 엔티티는 고르고 카메라를 맞추고, 씬·프리팹은 열고, 글 파일은 코드 편집기로, 그 밖의 에셋은 미리 본다.
#[must_use]
pub fn open(item: &QuickItem) -> Vec<Action> {
    match item.kind {
        QuickKind::Entity => vec![
            Action::Select(Some(item.target.clone())),
            Action::FrameSelected,
        ],
        QuickKind::Asset => {
            let path = item.target.as_str();
            let is = |suffix: &str| path.ends_with(suffix);
            if is(".scene.ron") || is(engine_scene::prefab::PREFAB_SUFFIX) {
                vec![Action::Guarded(Box::new(Action::Open(path.into())))]
            } else if is(".luau") || is(".ron") || is(".json") || is(".txt") || is(".md") {
                vec![Action::OpenCode(path.into(), None)]
            } else {
                vec![Action::ShowAsset(path.to_owned())]
            }
        }
        QuickKind::Command => commands()
            .into_iter()
            .filter(|(name, _)| *name == item.target)
            .map(|(_, action)| action)
            .take(1)
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_name_matches_rank_above_folder_and_scattered_matches() {
        let assets: Vec<String> = [
            "player/idle.png",
            "sprites/player.png",
            "scenes/play_area.scene.ron",
            "sounds/pop.wav",
        ]
        .iter()
        .map(|p| (*p).to_owned())
        .collect();
        let found = search(&EditorDoc::default(), &assets, "play");
        let order: Vec<&str> = found
            .iter()
            .filter(|i| i.kind == QuickKind::Asset)
            .map(|i| i.target.as_str())
            .collect();
        assert_eq!(
            order,
            [
                "sprites/player.png",
                "scenes/play_area.scene.ron",
                "player/idle.png"
            ]
        );
        assert!(
            found
                .iter()
                .any(|i| i.kind == QuickKind::Command && i.target == "Play")
        );
    }
}
