//! 에디터 동작: UI와 `editor.*` 명령이 같은 [`Action`]을 쌓고 [`apply_actions`]가 처리한다.

mod assets;
mod clipboard;
mod common;
mod console;
mod edit;
mod entity;
mod extras;
mod file;
mod overrides;
mod prefabs;
mod selection;
mod tiles;
mod view;

use std::path::PathBuf;

use engine_ecs::World;
use engine_reflect::Value;
use glam::DVec3;

pub use self::common::{display_name, name_value, slug};
pub use self::edit::resolve_edit;
pub use self::prefabs::load_prefabs;
use crate::doc::EditOp;
use crate::schema::EditorSchema;
use crate::viewport::ViewMode;
use crate::{code, play, preview};

/// 에디터 동작 하나.
#[derive(Debug, Clone)]
pub enum Action {
    /// 문서 편집 (Undo 한 칸).
    Edit {
        /// Undo 목록에 보일 이름.
        label: String,
        /// 연산.
        op: EditOp,
        /// 같은 키의 연속 편집은 하나로 합침 (드래그·타이핑).
        gesture: Option<String>,
    },
    /// 진행 중인 손동작 끝.
    EndGesture,
    /// 선택 (`None` = 해제). 함께 선택도 지운다.
    Select(Option<String>),
    /// 여럿 선택 (첫 키가 주 선택).
    SelectMany(Vec<String>),
    /// 선택에 넣거나 뺀다 (Ctrl+클릭).
    ToggleSelect(String),
    /// 주 선택부터 이 키까지 계층 순서로 선택 (Shift+클릭).
    SelectRange(String),
    /// 선택 모두에 같은 편집: 주 선택 값을 바꾸고, 바뀐 필드만 그 컴포넌트가 있는 다른 선택에도 넣는다. Undo 한 칸.
    EditAll {
        /// Undo 이름.
        label: String,
        /// 주 선택 키 (값의 기준).
        key: String,
        /// 컴포넌트.
        name: String,
        /// 주 선택의 새 값 (저장 모양).
        value: Value,
        /// 같은 키의 연속 편집은 하나로 합침.
        gesture: Option<String>,
    },
    /// 패널 크기를 바꾸고 저장한다.
    SetLayout(crate::PanelLayout),
    /// 타일맵 칸을 칠한다 (`.` = 지움).
    PaintTiles {
        /// 타일맵 엔티티 키.
        key: String,
        /// 층 번호.
        layer: usize,
        /// 칸 (x, y).
        cells: Vec<(usize, usize)>,
        /// 범례 글자.
        symbol: char,
        /// 같은 붓질은 Undo 한 칸.
        gesture: Option<String>,
    },
    /// 되돌리기.
    Undo,
    /// 다시 하기.
    Redo,
    /// 저장 (`None` = 지금 경로).
    Save(Option<PathBuf>),
    /// 씬 열기.
    Open(PathBuf),
    /// 에셋을 뷰포트 가운데에 미리 보기 (효과 재생·시트 클립 재생, 빈 경로 = 끔). 문서는 그대로.
    PreviewAsset(String, Option<String>),
    /// 새 씬.
    New,
    /// 새 엔티티 (부모, 위치).
    CreateEntity {
        /// 부모 키.
        parent: Option<String>,
        /// 월드 위치.
        at: DVec3,
    },
    /// 선택한 엔티티들(자손 포함) 지우기. Undo 한 칸.
    DeleteSelected,
    /// 선택한 엔티티들(자손 포함) 복제. 복제본이 새 선택. Undo 한 칸.
    DuplicateSelected,
    /// 에셋을 장면에 놓기 (에셋 폴더 기준 경로, UID, 임포터, 위치).
    PlaceAsset {
        /// 경로.
        path: String,
        /// 에셋 UID (씬 참조에 적는다).
        uid: String,
        /// 임포터 (`image`, `gltf`).
        importer: String,
        /// 월드 위치.
        at: DVec3,
    },
    /// 선택한 것으로 카메라 맞추기.
    FrameSelected,
    /// 보기 방식 바꾸기.
    SetMode(ViewMode),
    /// 문서를 임시 씬으로 써서 게임을 실행한다.
    Play,
    /// 실행 중인 게임을 끝낸다.
    Stop,
    /// 실행 중인 게임 일시정지 ↔ 재개.
    TogglePause,
    /// 실행 중인 게임 한 프레임.
    Step,
    /// 엔티티(자손 포함)를 프리팹 파일로 만들고 그 자리를 인스턴스로 바꾼다.
    MakePrefab {
        /// 엔티티 키.
        key: String,
        /// 저장할 경로 (에셋 폴더 기준, `.prefab.ron`). `None`이면 `prefabs/<이름>.prefab.ron`.
        path: Option<String>,
    },
    /// 프리팹 인스턴스를 보통 엔티티로 푼다 (덮어쓴 값 반영, 안쪽 프리팹까지).
    UnpackPrefab {
        /// 인스턴스 키.
        key: String,
    },
    /// 프리팹 안 엔티티의 덮어쓰기를 지운다 (프리팹 값으로 되돌림).
    RevertOverride {
        /// 엔티티 키 (펼친 키).
        key: String,
        /// 컴포넌트 (`None` = 이 엔티티의 덮어쓰기 전부).
        component: Option<String>,
    },
    /// 프리팹 안 엔티티의 덮어쓰기를 프리팹 파일에 써 넣고 덮어쓰기를 지운다.
    ApplyOverride {
        /// 엔티티 키 (펼친 키).
        key: String,
        /// 컴포넌트 (`None` = 이 엔티티의 덮어쓰기 전부).
        component: Option<String>,
    },
    /// 프리팹 파일을 다시 읽는다 (밖에서 고쳤을 때).
    ReloadPrefabs,
    /// 저장하지 않은 변경이 있으면 먼저 묻고(저장·버리기·취소) 이어서 한다.
    Guarded(Box<Action>),
    /// 에디터를 끝낸다.
    Quit,
    /// 엔티티 키를 바꾼다 (선택도 따라간다).
    Rename {
        /// 지금 키.
        key: String,
        /// 새 키.
        to: String,
    },
    /// 엔티티들의 부모를 한 번에 바꾼다 (`None` = 최상위). Undo 한 칸.
    Reparent {
        /// 옮길 엔티티 키들.
        keys: Vec<String>,
        /// 새 부모 키.
        parent: Option<String>,
    },
    /// 컴포넌트 값을 컴포넌트 클립보드에 담는다.
    CopyComponent {
        /// 엔티티 키.
        key: String,
        /// 컴포넌트 이름.
        name: String,
    },
    /// 컴포넌트 클립보드의 값을 엔티티에 붙인다 (있으면 덮어쓴다).
    PasteComponent {
        /// 엔티티 키.
        key: String,
    },
    /// 컴포넌트를 기본값으로 되돌린다.
    ResetComponent {
        /// 엔티티 키.
        key: String,
        /// 컴포넌트 이름.
        name: String,
    },
    /// 선택한 엔티티들(자손 포함)을 클립보드에 담는다.
    Copy,
    /// 선택한 엔티티들을 클립보드에 담고 지운다.
    Cut,
    /// 클립보드의 엔티티들을 새 키로 넣고 고른다.
    Paste,
    /// 화면 사각형(포인트) 안에 보이는 엔티티를 고른다 (`add`면 지금 선택에 더한다).
    SelectRect {
        /// 사각형의 두 모서리 (x0, y0, x1, y1).
        rect: [f32; 4],
        /// 지금 선택에 더할지.
        add: bool,
    },
    /// 스냅 간격·격자 표시를 바꾸고 저장한다.
    SetSnap(crate::viewport::Snap),
    /// 환경 설정을 바꾸고 저장한다.
    SetSettings(crate::Settings),
    /// 새 에셋 파일을 만든다 (에셋 폴더 기준 경로, 확장자는 알아서 붙는다).
    CreateAsset(crate::AssetKind, String),
    /// 에셋과 `.meta`를 옮기고 씬들의 참조 경로를 고친다.
    MoveAsset {
        /// 지금 경로.
        from: String,
        /// 새 경로.
        to: String,
    },
    /// 에셋과 `.meta`를 지운다.
    DeleteAsset(String),
    /// 바깥 파일들을 에셋 폴더의 `folder`로 복사해 들여온다.
    ImportFiles {
        /// 복사할 파일들.
        files: Vec<PathBuf>,
        /// 넣을 폴더 (에셋 폴더 기준, `""` = 맨 위).
        folder: String,
    },
    /// 외부 편집기로 파일을 연다 (`None` = 프로젝트 폴더).
    OpenExternal(Option<PathBuf>, usize),
    /// 파일 탐색기에서 보여 준다.
    Reveal(PathBuf),
    /// 코드 편집기에 텍스트 파일을 열고 그 줄로 간다.
    OpenCode(PathBuf, Option<usize>),
    /// 코드 편집기의 파일 내용을 바꾼다 (저장 전).
    SetCode(PathBuf, String),
    /// 코드 편집기의 파일을 저장한다 (`None` = 보고 있는 파일). Luau는 문법을 검사한다.
    SaveCode(Option<PathBuf>),
    /// 코드 편집기의 파일을 닫는다 (저장하지 않은 내용은 버린다).
    CloseCode(PathBuf),
    /// 코드 편집기에서 바뀐 파일을 모두 저장한다.
    SaveAllCode,
    /// 코드 편집기에서 저장하지 않은 내용을 모두 버린다.
    DiscardCode,
    /// 명령 한 줄을 실행한다 (`이름 {JSON 인자}`): `editor.*`는 에디터에서, 나머지는 실행 중인 게임에서.
    Console(String),
    /// 로그를 비운다.
    ClearLog,
    /// 실행 중인 게임을 다시 빌드하고 월드를 유지한 채 재시작한다.
    Reload,
    /// 그림 없는 것의 모양 표시 범위를 바꾸고 저장한다.
    SetHelpers(crate::viewport::HelperMode),
    /// 기즈모 종류·기준 축을 바꾼다 (준 것만).
    SetGizmo {
        /// 종류.
        mode: Option<crate::viewport::GizmoMode>,
        /// 기준 축.
        space: Option<crate::viewport::GizmoSpace>,
    },
    /// 주 선택을 기즈모 축으로 움직인다 (이동 = 거리, 회전 = 도, 크기 = 배율). Undo 한 칸.
    Nudge {
        /// 축 (0 = X, 1 = Y, 2 = Z).
        axis: usize,
        /// 양.
        amount: f64,
    },
    /// 지금 자동 저장 사본을 쓴다.
    AutosaveNow,
    /// 남아 있던 자동 저장 사본을 복구하거나(`true`) 버린다.
    Recover(bool),
    /// 실행 중인 게임의 엔티티를 고르고(`None` = 해제) 목록·값을 다시 읽는다.
    LiveSelect(Option<String>),
    /// 실행 중인 게임의 컴포넌트 필드를 바꾼다 (씬 파일은 그대로).
    LiveSet {
        /// 게임 엔티티 (이름, 씬 키, 또는 ID).
        entity: String,
        /// 컴포넌트 이름.
        component: String,
        /// 필드 경로 (빈 문자열 = 컴포넌트 전체).
        path: String,
        /// 새 값.
        value: serde_json::Value,
    },
    /// 배포 묶음을 뒤에서 만든다.
    Package {
        /// 출시용 (콘솔 창 없음 + 에셋 묶음 파일).
        ship: bool,
        /// 개발 빌드로 빠르게.
        debug: bool,
    },
    /// 에셋 브라우저에서 그 에셋이 있는 폴더를 보여 준다.
    ShowAsset(String),
}

/// 쌓인 동작.
#[derive(Debug, Default)]
pub struct PendingActions(pub Vec<Action>);

/// 동작을 쌓는다 (다음 [`apply_actions`]에서 처리).
pub fn push(world: &mut World, action: Action) {
    if let Some(pending) = world.resource_mut::<PendingActions>() {
        pending.0.push(action);
    }
}

/// 이번 프레임에 쌓인 동작을 처리한다 (`Update`, 독점 시스템).
pub fn apply_actions(world: &mut World) {
    let actions = world
        .resource_mut::<PendingActions>()
        .map_or_default(|p| std::mem::take(&mut p.0));
    for action in actions {
        apply_one(world, action);
    }
}

/// 동작 하나를 지금 처리한다 (명령이 결과를 바로 돌려줄 때).
pub fn apply_now(world: &mut World, action: Action) {
    apply_one(world, action);
}

/// 동작 하나를 처리하고 프리팹 펼친 모양을 맞춘다.
fn apply_one(world: &mut World, action: Action) {
    let schema = EditorSchema::of(world);
    apply_action(world, &schema, action);
    prefabs::ensure_prefabs(world);
}

/// 동작 종류에 맞는 처리 함수로 넘긴다.
fn apply_action(world: &mut World, schema: &EditorSchema, action: Action) {
    match action {
        Action::Edit { label, op, gesture } => {
            edit::apply_edit(world, schema, &label, op, gesture.as_deref());
        }
        Action::EndGesture => edit::end_gesture(world),
        Action::Select(key) => selection::select(world, key),
        Action::SelectMany(keys) => selection::select_many(world, keys),
        Action::ToggleSelect(key) => selection::toggle_select(world, key),
        Action::SelectRange(key) => selection::select_range(world, &key),
        Action::EditAll {
            label,
            key,
            name,
            value,
            gesture,
        } => edit::edit_all(world, schema, label, &key, &name, &value, gesture),
        Action::PaintTiles {
            key,
            layer,
            cells,
            symbol,
            gesture,
        } => tiles::paint_tiles(world, schema, &key, layer, &cells, symbol, gesture),
        Action::SetLayout(layout) => view::set_layout(world, layout),
        Action::Undo => edit::undo(world),
        Action::Redo => edit::redo(world),
        Action::Save(path) => file::save(world, path),
        Action::Open(path) => file::open(world, &path),
        Action::PreviewAsset(path, clip) => {
            preview::preview_asset(world, &path, clip.as_deref());
        }
        Action::New => file::new_scene(world),
        Action::CreateEntity { parent, at } => entity::create_entity(world, schema, parent, at),
        Action::DeleteSelected => entity::delete_selected(world),
        Action::DuplicateSelected => entity::duplicate_selected(world),
        Action::PlaceAsset {
            path,
            uid,
            importer,
            at,
        } => entity::place_asset(world, schema, &path, &uid, &importer, at),
        Action::FrameSelected => view::frame_selected(world),
        Action::SetMode(mode) => view::set_mode(world, mode),
        Action::Play => play::start(world),
        Action::Stop => play::stop(world),
        Action::TogglePause => play::toggle_pause(world),
        Action::Step => play::step(world),
        Action::MakePrefab { key, path } => prefabs::make_prefab(world, &key, path),
        Action::UnpackPrefab { key } => prefabs::unpack_prefab(world, &key),
        Action::RevertOverride { key, component } => {
            overrides::revert_override(world, &key, component);
        }
        Action::ApplyOverride { key, component } => {
            overrides::apply_override(world, &key, component);
        }
        Action::ReloadPrefabs => prefabs::reload_prefabs(world),
        other => apply_tool_action(world, other),
    }
}

/// 문서 편집이 아닌 동작(파일·에셋·코드·선택·설정)을 처리 함수로 넘긴다.
fn apply_tool_action(world: &mut World, action: Action) {
    match action {
        Action::Guarded(next) => file::guarded(world, *next),
        Action::Quit => engine_app::request_exit(world, engine_app::AppExit::Success),
        Action::Rename { key, to } => entity::rename(world, &key, &to),
        Action::Reparent { keys, parent } => entity::reparent(world, &keys, parent),
        Action::CopyComponent { key, name } => clipboard::copy_component(world, &key, &name),
        Action::PasteComponent { key } => clipboard::paste_component(world, &key),
        Action::ResetComponent { key, name } => clipboard::reset_component(world, &key, &name),
        Action::Copy => clipboard::copy_selected(world, false),
        Action::Cut => clipboard::copy_selected(world, true),
        Action::Paste => clipboard::paste(world),
        Action::SelectRect { rect, add } => selection::select_rect(world, rect, add),
        Action::SetSnap(snap) => view::set_snap(world, snap),
        Action::SetSettings(settings) => view::set_settings(world, settings),
        Action::CreateAsset(kind, path) => assets::create(world, kind, &path),
        Action::MoveAsset { from, to } => assets::move_asset(world, &from, &to),
        Action::DeleteAsset(path) => assets::delete(world, &path),
        Action::ImportFiles { files, folder } => assets::import(world, &files, &folder),
        Action::OpenExternal(path, line) => assets::open_external(world, path, line),
        Action::Reveal(path) => assets::reveal(world, &path),
        Action::OpenCode(path, line) => code::open(world, &path, line),
        Action::SetCode(path, text) => code::set_text(world, &path, text),
        Action::SaveCode(path) => code::save(world, path.as_deref()),
        Action::CloseCode(path) => code::close(world, &path),
        Action::SaveAllCode => code::save_all(world),
        Action::DiscardCode => code::discard(world),
        Action::Console(line) => console::run(world, &line),
        Action::ClearLog => {
            if let Some(s) = world.resource_mut::<crate::EditorState>() {
                s.log.clear();
            }
        }
        Action::Reload => play::reload(world),
        other => extras::apply(world, other),
    }
}
