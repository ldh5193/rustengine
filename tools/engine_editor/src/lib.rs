//! 독립 에디터: 게임 코드를 링크하지 않고, 게임이 내보낸 스키마와 텍스트 씬으로 씬·프리팹을 편집한다.

pub mod actions;
pub mod assets_panel;
pub mod commands;
pub mod doc;
pub mod inspector;
pub mod play;
pub mod preview;
pub mod project;
pub mod schema;
pub mod terrain_tool;
pub mod text;
pub mod ui;
pub mod viewport;

use std::path::PathBuf;

use engine_app::{App, Plugin, Stage};

pub use crate::actions::{Action, apply_actions};
pub use crate::doc::{EditOp, EditorDoc, History};
pub use crate::project::Project;
pub use crate::schema::EditorSchema;
pub use crate::viewport::{EditorCamera, GizmoMode, ViewMode};

/// 에디터 UI 상태 (문서에 저장되지 않음).
#[derive(Debug)]
pub struct EditorState {
    /// 선택한 엔티티 키 (여럿이면 주 선택 — 인스펙터·기즈모가 보는 것).
    pub selected: Option<String>,
    /// 함께 선택한 엔티티 키 (주 선택 제외).
    pub extra: Vec<String>,
    /// 패널 크기 (`.engine/editor/settings.json`에 저장).
    pub layout: PanelLayout,
    /// 다음 프레임에 패널 크기를 `layout`으로 강제 (`editor.layout`).
    pub force_layout: bool,
    /// 패널 크기가 바뀌어 아직 저장하지 않음.
    pub layout_dirty: bool,
    /// 기즈모 종류.
    pub gizmo: GizmoMode,
    /// 진행 중인 기즈모 드래그.
    pub drag: Option<viewport::GizmoDrag>,
    /// 에디터 로그 (최근 것이 끝).
    pub log: Vec<String>,
    /// 에셋 브라우저에서 보고 있는 폴더 (`""` = 맨 위).
    pub folder: String,
    /// 아래 패널 탭.
    pub bottom_tab: BottomTab,
    /// 컴포넌트 추가 검색어.
    pub add_filter: String,
    /// 이름 바꾸는 중인 엔티티 키와 입력 중인 키.
    pub renaming: Option<(String, String)>,
    /// "열기" 목록에 보일 씬·프리팹 파일 (에셋 폴더 기준).
    pub scenes: Vec<String>,
    /// 최근에 열거나 저장한 파일 (최근 것이 앞, `.engine/editor/settings.json`에 저장).
    pub recent: Vec<String>,
    /// 한글 글꼴을 넣었는지.
    pub fonts_installed: bool,
    /// 타일 붓 (켜져 있으면 뷰포트 왼쪽 끌기가 선택한 타일맵을 칠한다).
    pub tile_brush: Option<TileBrush>,
    /// 붓질 번호 (붓질 하나 = Undo 한 칸).
    pub tile_stroke: u64,
    /// 지형 붓 (켜져 있으면 선택한 지형을 뷰포트에서 끌어 고친다, B 키)
    pub terrain_brush: Option<terrain_tool::TerrainBrush>,
    /// 고쳐서 저장할 때 PNG로 쓸 지형
    pub terrain_edited: Vec<String>,
    /// 마지막 화면 크기 (포인트, 화면 좌표 명령이 쓴다)
    pub screen: (f32, f32),
}

/// 타일 붓: 층과 글자 (`.` = 지우개), 칠하는 방식.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TileBrush {
    /// 층 번호
    pub layer: usize,
    /// 범례 글자 (`.` = 지움)
    pub symbol: char,
    /// 칠하는 방식
    pub mode: BrushMode,
    /// 사각형 붓의 끌기 시작 칸
    pub anchor: Option<(usize, usize)>,
}

/// 타일 붓 방식.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BrushMode {
    /// 끌면서 칸마다
    #[default]
    Point,
    /// 끌어서 사각형
    Rect,
    /// 클릭한 칸과 이어진 같은 글자 칸 모두
    Fill,
}

impl Default for EditorState {
    fn default() -> Self {
        Self {
            selected: None,
            extra: Vec::new(),
            layout: PanelLayout::default(),
            force_layout: false,
            layout_dirty: false,
            gizmo: GizmoMode::Move,
            drag: None,
            log: Vec::new(),
            folder: String::new(),
            bottom_tab: BottomTab::Assets,
            add_filter: String::new(),
            renaming: None,
            scenes: Vec::new(),
            recent: Vec::new(),
            fonts_installed: false,
            tile_brush: None,
            tile_stroke: 0,
            terrain_brush: None,
            terrain_edited: Vec::new(),
            screen: (1280.0, 720.0),
        }
    }
}

impl EditorState {
    /// 선택한 키 전부 (주 선택이 맨 앞).
    #[must_use]
    pub fn selection(&self) -> Vec<String> {
        self.selected
            .iter()
            .chain(
                self.extra
                    .iter()
                    .filter(|k| self.selected.as_ref() != Some(*k)),
            )
            .cloned()
            .collect()
    }

    /// 선택돼 있는지 (주 선택 또는 함께 선택).
    #[must_use]
    pub fn is_selected(&self, key: &str) -> bool {
        self.selected.as_deref() == Some(key) || self.extra.iter().any(|k| k == key)
    }

    /// 로그 한 줄 (에디터 패널 + tracing).
    pub fn log(&mut self, line: impl Into<String>) {
        let line = line.into();
        tracing::info!(target: "editor", "{line}");
        self.log.push(line);
        if self.log.len() > 500 {
            self.log.drain(..100);
        }
    }
}

/// 에디터 패널 크기 (논리 포인트, 설정 파일에 저장).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PanelLayout {
    /// 왼쪽 계층 패널 너비.
    pub left: f32,
    /// 오른쪽 인스펙터 너비.
    pub right: f32,
    /// 아래 에셋·로그 패널 높이.
    pub bottom: f32,
}

impl Default for PanelLayout {
    fn default() -> Self {
        Self {
            left: 230.0,
            right: 320.0,
            bottom: 170.0,
        }
    }
}

/// 아래 패널 탭.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BottomTab {
    /// 에셋 브라우저.
    Assets,
    /// 로그.
    Log,
}

/// 에디터 기능: 문서·Undo·미리 보기·UI·명령.
#[derive(Debug, Clone)]
pub struct EditorPlugin {
    /// 프로젝트 설정.
    pub project: Project,
    /// 시작할 때 열 씬 (에셋 폴더 기준 또는 경로).
    pub open: Option<PathBuf>,
}

impl Plugin for EditorPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(self.project.clone())
            .insert_resource(EditorDoc::default())
            .insert_resource(History::default())
            .insert_resource(EditorState::default())
            .insert_resource(EditorCamera::default())
            .insert_resource(preview::Preview::default())
            .insert_resource(actions::PendingActions::default())
            .insert_resource(assets_panel::Thumbnails::default())
            .insert_resource(play::PlaySession::default())
            .add_startup_system(project::load_schema)
            .add_systems(Stage::Update, project::poll_schema)
            .add_systems(Stage::Update, watch_prefab_files)
            .add_systems(Stage::Update, ui::editor_ui)
            .add_systems(Stage::Update, apply_actions)
            .add_systems(Stage::Update, viewport::drive_camera)
            .add_systems(Stage::Update, preview::sync_preview)
            .add_systems(Stage::Update, play::poll_play);
        commands::register(app);
        let open = self.open.clone();
        app.add_startup_system(move |world: &mut engine_ecs::World| {
            project::scan_scenes(world);
            project::load_settings(world);
            let last = world
                .resource::<EditorState>()
                .and_then(|s| s.recent.first().cloned())
                .map(PathBuf::from);
            if let Some(path) = open.clone().or(last) {
                actions::push(world, Action::Open(path));
            }
        });
    }
}

#[cfg(test)]
mod tests;

/// 마지막으로 본 프리팹 변경 번호.
#[derive(Debug, Default)]
struct SeenPrefabChanges(u64);

/// 프리팹 파일이 밖에서 바뀌면 열린 문서가 쓰는 프리팹을 다시 읽는다.
fn watch_prefab_files(world: &mut engine_ecs::World) {
    let Some(changes) = world.resource::<engine::PrefabChanges>().cloned() else {
        return;
    };
    let seen = world.resource::<SeenPrefabChanges>().map_or(0, |s| s.0);
    if changes.generation == seen {
        return;
    }
    world.insert_resource(SeenPrefabChanges(changes.generation));
    let used = world.resource::<doc::EditorDoc>().is_some_and(|d| {
        changes
            .paths
            .iter()
            .any(|p| d.prefab_texts.contains_key(p.as_str()))
    });
    if used {
        actions::push(world, actions::Action::ReloadPrefabs);
    }
}
