//! 씬 전환 연출과 비동기 로딩: 페이드 아웃 → 옛 씬 지우기·(로딩 화면) → 읽기·이미지 미리 읽기 → 새 씬 → 페이드 인.

use std::sync::{Arc, Mutex};

use engine_asset::{AssetId, AssetRef, AssetServer, Assets, Image, LoadState};
use engine_ecs::{Component, Entity, World};
use engine_graphics::{Color, ScreenFade};
use engine_reflect::{Reflect, Value};
use engine_scene::SceneDoc;

use crate::SceneFlow;

/// 로딩 진행을 받는 컴포넌트 (로딩 화면 씬의 UI가 `{엔티티:SceneProgress.progress}`로 묶는다).
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct SceneProgress {
    /// 0~1
    pub progress: f32,
    /// 읽는 씬
    pub path: String,
}

/// 씬 바꾸기 방식.
#[derive(Debug, Clone, PartialEq)]
pub struct SceneChange {
    /// 씬 경로
    pub path: String,
    /// 페이드 (초, 나가기·들어오기 합, 0 = 없음)
    pub fade: f32,
    /// 페이드 색
    pub color: Color,
    /// 파일 읽기를 백그라운드 스레드에서 (헤드리스는 결정적으로 같은 프레임 순서)
    pub background: bool,
    /// 읽는 동안 덧붙일 로딩 화면 씬
    pub loading_screen: Option<String>,
    /// 로딩 화면을 적어도 이만큼(초) 보인다 (깜박임 막기)
    pub min_screen: f32,
}

impl SceneChange {
    /// 효과 없이 바꾸기.
    #[must_use]
    pub fn to(path: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            fade: 0.0,
            color: Color::BLACK,
            background: false,
            loading_screen: None,
            min_screen: 0.0,
        }
    }

    /// 로딩 화면을 적어도 `seconds`초 보인다.
    #[must_use]
    pub fn min_screen(mut self, seconds: f32) -> Self {
        self.min_screen = seconds.max(0.0);
        self
    }

    /// `seconds`초 페이드 (절반 나가기, 절반 들어오기).
    #[must_use]
    pub fn fade(mut self, seconds: f32) -> Self {
        self.fade = seconds.max(0.0);
        self
    }

    /// 페이드 색.
    #[must_use]
    pub fn color(mut self, color: Color) -> Self {
        self.color = color;
        self
    }

    /// 백그라운드로 읽고 이미지를 미리 읽은 뒤 바꾼다 (로딩 화면 `screen`이 있으면 그동안 덧붙임).
    #[must_use]
    pub fn background(mut self, screen: Option<&str>) -> Self {
        self.background = true;
        self.loading_screen = screen.map(str::to_owned);
        self
    }
}

/// 진행 단계.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadPhase {
    /// 화면을 덮는 중
    FadeOut,
    /// 파일을 읽는 중
    Reading,
    /// 이미지를 미리 읽는 중
    Preloading,
    /// 화면을 여는 중
    FadeIn,
}

impl LoadPhase {
    /// 이름.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::FadeOut => "fade_out",
            Self::Reading => "reading",
            Self::Preloading => "preloading",
            Self::FadeIn => "fade_in",
        }
    }
}

type Shared = Arc<Mutex<Option<Result<String, String>>>>;

/// 진행 중인 씬 바꾸기.
#[derive(Debug)]
pub struct Loading {
    /// 요청
    pub change: SceneChange,
    /// 단계
    pub phase: LoadPhase,
    /// 0~1
    pub progress: f32,
    /// 이 단계에서 흐른 시간 (초)
    pub elapsed: f32,
    text: Option<String>,
    reading: Option<Shared>,
    images: Vec<AssetId>,
    screen: Vec<Entity>,
    cleared: bool,
    shown: f32,
}

impl Loading {
    pub(crate) fn new(change: SceneChange) -> Self {
        let phase = if change.fade > 0.0 {
            LoadPhase::FadeOut
        } else {
            LoadPhase::Reading
        };
        Self {
            change,
            phase,
            progress: 0.0,
            elapsed: 0.0,
            text: None,
            reading: None,
            images: Vec::new(),
            screen: Vec::new(),
            cleared: false,
            shown: 0.0,
        }
    }
}

fn set_fade(world: &mut World, color: Color, alpha: f32) {
    if !world.contains_resource::<ScreenFade>() {
        world.insert_resource(ScreenFade::default());
    }
    if let Some(fade) = world.resource_mut::<ScreenFade>() {
        fade.color = color;
        fade.alpha = alpha.clamp(0.0, 1.0);
    }
}

/// 씬 값 트리에서 이미지 참조(`.png`)를 모은다.
fn image_refs(value: &Value, out: &mut Vec<AssetRef>) {
    match value {
        Value::Struct(fields) => {
            let field = |name: &str| {
                fields
                    .iter()
                    .find(|(n, _)| n == name)
                    .and_then(|(_, v)| match v {
                        Value::String(s) => Some(s.clone()),
                        _ => None,
                    })
            };
            let png = |p: &String| {
                std::path::Path::new(p)
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("png"))
            };
            if let Some(path) = field("path").filter(png) {
                out.push(AssetRef {
                    uid: field("uid"),
                    path,
                });
            }
            for (_, v) in fields {
                image_refs(v, out);
            }
        }
        Value::List(items) | Value::Tuple(items) => {
            for v in items {
                image_refs(v, out);
            }
        }
        Value::Map(pairs) => {
            for (_, v) in pairs {
                image_refs(v, out);
            }
        }
        Value::Enum { data, .. } => image_refs(data, out),
        Value::Option(Some(inner)) => image_refs(inner, out),
        _ => {}
    }
}

fn start_reading(world: &World, loading: &mut Loading) {
    let file = engine_asset::AssetServer::resolve_path(world, &loading.change.path);
    let headless = world
        .resource::<engine_app::AppArgs>()
        .is_none_or(|a| a.headless && a.remote.is_none());
    if !loading.change.background || headless {
        loading.text = Some(
            engine_platform::fs::read_text(&file)
                .map_err(|e| format!("{}: {e}", file.display()))
                .unwrap_or_default(),
        );
        return;
    }
    let shared: Shared = Arc::new(Mutex::new(None));
    let slot = Arc::clone(&shared);
    let spawned = engine_platform::thread::spawn_named("scene-load", move || {
        let result =
            engine_platform::fs::read_text(&file).map_err(|e| format!("{}: {e}", file.display()));
        if let Ok(mut slot) = slot.lock() {
            *slot = Some(result);
        }
    });
    if let Err(error) = spawned {
        tracing::warn!(%error, "씬 읽기 스레드를 만들지 못해 바로 읽습니다");
        loading.change.background = false;
        start_reading(world, loading);
        return;
    }
    loading.reading = Some(shared);
}

fn begin_preload(world: &mut World, loading: &mut Loading, text: &str) -> Result<(), String> {
    let doc = SceneDoc::parse(text).map_err(|e| format!("{}: {e}", loading.change.path))?;
    let mut refs = Vec::new();
    for entity in &doc.entities {
        for (_, value) in &entity.components {
            image_refs(value, &mut refs);
        }
    }
    let (Some(mut server), Some(mut images)) = (
        world.remove_resource::<AssetServer>(),
        world.remove_resource::<Assets<Image>>(),
    ) else {
        return Ok(());
    };
    for reference in &refs {
        if let Some(id) = server.resolve(reference)
            && !loading.images.contains(&id)
        {
            server.request(id, &mut images);
            loading.images.push(id);
        }
    }
    world.insert_resource(server);
    world.insert_resource(images);
    Ok(())
}

fn preloaded(world: &World, loading: &Loading) -> usize {
    loading
        .images
        .iter()
        .filter(|id| {
            world
                .resource::<Assets<Image>>()
                .is_some_and(|i| i.get(**id).is_some())
                || world
                    .resource::<AssetServer>()
                    .is_some_and(|s| matches!(s.state(**id), Some(LoadState::Failed(_))))
        })
        .count()
}

fn publish_progress(world: &mut World, path: &str, progress: f32) {
    let targets: Vec<Entity> = world
        .query::<(Entity, &SceneProgress)>()
        .map(|(e, _)| e)
        .collect();
    for e in targets {
        if let Some(p) = world.get_mut::<SceneProgress>(e) {
            p.progress = progress;
            path.clone_into(&mut p.path);
        }
    }
}

/// 덮인 뒤 처음 한 번: 옛 씬을 지우고 로딩 화면을 덧붙인다.
fn show_loading_screen(world: &mut World, loading: &mut Loading) {
    if loading.cleared {
        return;
    }
    loading.cleared = true;
    if let Err(error) = crate::clear_scene(world) {
        tracing::warn!(%error, "옛 씬을 지우지 못했습니다");
    }
    let Some(screen) = loading.change.loading_screen.clone() else {
        return;
    };
    let file = engine_asset::AssetServer::resolve_path(world, &screen);
    match engine_scene::load_scene_file(world, &file) {
        Ok(report) => {
            loading.screen = report.entities.into_iter().map(|(_, e)| e).collect();
            for e in &loading.screen {
                world.insert(*e, crate::Persistent);
            }
        }
        Err(error) => tracing::warn!(%screen, %error, "로딩 화면을 읽지 못했습니다"),
    }
}

/// 진행 중인 씬 바꾸기를 한 프레임 진행한다 (`Last`).
pub(crate) fn drive(world: &mut World) {
    let Some(mut loading) = world
        .resource_mut::<SceneFlow>()
        .and_then(|f| f.loading.take())
    else {
        return;
    };
    let dt = world
        .resource::<engine_time::Time>()
        .map_or(0.0, engine_time::Time::delta_secs);
    loading.elapsed += dt;
    let half = loading.change.fade * 0.5;
    let color = loading.change.color;
    let mut done = false;
    match loading.phase {
        LoadPhase::FadeOut => {
            let alpha = if half > 0.0 {
                loading.elapsed / half
            } else {
                1.0
            };
            set_fade(world, color, alpha);
            if alpha >= 1.0 {
                loading.phase = LoadPhase::Reading;
                loading.elapsed = 0.0;
            }
        }
        LoadPhase::Reading => {
            loading.shown += dt;
            show_loading_screen(world, &mut loading);
            if loading.text.is_none() && loading.reading.is_none() {
                start_reading(world, &mut loading);
            }
            if let Some(shared) = &loading.reading
                && let Some(result) = shared.lock().ok().and_then(|mut s| s.take())
            {
                loading.reading = None;
                match result {
                    Ok(text) => loading.text = Some(text),
                    Err(error) => {
                        fail(world, &mut loading, error);
                        done = true;
                    }
                }
            }
            if !done && let Some(text) = loading.text.clone() {
                loading.progress = 0.1;
                match begin_preload(world, &mut loading, &text) {
                    Ok(()) => {
                        loading.phase = LoadPhase::Preloading;
                        loading.elapsed = 0.0;
                    }
                    Err(error) => {
                        fail(world, &mut loading, error);
                        done = true;
                    }
                }
            }
        }
        LoadPhase::Preloading => {
            loading.shown += dt;
            let total = loading.images.len();
            let ready = preloaded(world, &loading);
            #[expect(clippy::cast_precision_loss, reason = "이미지 수 비율")]
            let ratio = if total == 0 {
                1.0
            } else {
                ready as f32 / total as f32
            };
            loading.progress = 0.1 + 0.9 * ratio;
            if ready >= total && loading.shown >= loading.change.min_screen {
                for e in std::mem::take(&mut loading.screen) {
                    world.despawn_recursive(e);
                }
                let text = loading.text.take().unwrap_or_default();
                let path = loading.change.path.clone();
                let result = crate::replace_scene(world, &path, &text);
                if let Some(flow) = world.resource_mut::<SceneFlow>() {
                    flow.error = result.err();
                }
                loading.progress = 1.0;
                loading.phase = LoadPhase::FadeIn;
                loading.elapsed = 0.0;
                if half <= 0.0 {
                    set_fade(world, color, 0.0);
                    done = true;
                }
            }
        }
        LoadPhase::FadeIn => {
            let alpha = 1.0 - loading.elapsed / half.max(1e-6);
            set_fade(world, color, alpha);
            done = alpha <= 0.0;
        }
    }
    let progress = loading.progress;
    let path = loading.change.path.clone();
    publish_progress(world, &path, progress);
    if !done && let Some(flow) = world.resource_mut::<SceneFlow>() {
        flow.loading = Some(loading);
    }
}

fn fail(world: &mut World, loading: &mut Loading, error: String) {
    tracing::error!(path = %loading.change.path, %error, "씬 읽기 실패");
    for e in std::mem::take(&mut loading.screen) {
        world.despawn_recursive(e);
    }
    set_fade(world, loading.change.color, 0.0);
    if let Some(flow) = world.resource_mut::<SceneFlow>() {
        flow.error = Some(error);
    }
}
