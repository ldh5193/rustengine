//! rustengine 파사드: 게임이 의존하는 단 하나의 크레이트.
//!
//! ```no_run
//! use engine::prelude::*;
//!
//! fn main() {
//!     let args = AppArgs::from_env().unwrap_or_default();
//!     let mut app = App::new();
//!     app.add_plugins(DefaultPlugins::new(args));
//!     std::process::exit(app.run().code());
//! }
//! ```

#[cfg(feature = "ai")]
pub use engine_ai as ai;
#[cfg(feature = "anim")]
pub use engine_anim as anim;
pub use engine_app as app;
pub use engine_asset as asset;
#[cfg(feature = "audio")]
pub use engine_audio as audio;
#[cfg(feature = "physics3d")]
pub use engine_camera as camera;
pub use engine_command as command;
#[cfg(feature = "devtools")]
pub use engine_devtools as devtools;
pub use engine_diag as diag;
pub use engine_ecs as ecs;
#[cfg(feature = "flow")]
pub use engine_flow as flow;
pub use engine_graph as graph;
pub use engine_graphics as graphics;
pub use engine_input as input;
pub use engine_live as live;
#[cfg(feature = "nav")]
pub use engine_nav as nav;
#[cfg(feature = "nav3d")]
pub use engine_nav3d as nav3d;
#[cfg(feature = "net")]
pub use engine_net as net;
#[cfg(feature = "particles")]
pub use engine_particles as particles;
#[cfg(feature = "physics")]
pub use engine_physics_2d as physics;
#[cfg(feature = "physics3d")]
pub use engine_physics_3d as physics3d;
pub use engine_reflect as reflect;
#[cfg(feature = "remote")]
pub use engine_remote as remote;
#[cfg(feature = "render")]
pub use engine_render as render;
pub use engine_scene as scene;
#[cfg(feature = "script")]
pub use engine_script as script;
#[cfg(feature = "terrain")]
pub use engine_terrain as terrain;
#[cfg(feature = "tilemap")]
pub use engine_tilemap as tilemap;
pub use engine_time as time;
pub use engine_transform as transform;
#[cfg(feature = "tween")]
pub use engine_tween as tween;
#[cfg(feature = "ui")]
pub use engine_ui as ui;
#[cfg(feature = "ui")]
pub use engine_widgets as widgets;
#[cfg(feature = "window")]
pub use engine_window as window;

mod prefab_reload;
#[cfg(feature = "window")]
mod window_mode;

pub use prefab_reload::{PrefabChanges, PrefabReload};

use std::io::Write;

use engine_app::{App, AppArgs, ClockMode, Plugin, Rng};
use engine_diag::LogConfig;
use engine_time::Time;

/// 자주 쓰는 타입 모음. `use engine::prelude::*;`
pub mod prelude {
    pub use crate::DefaultPlugins;
    #[cfg(feature = "ai")]
    pub use engine_ai::{BbValue, BehaviorTree, Blackboard, BtAction, BtAppExt, BtContext, Status};
    #[cfg(feature = "anim")]
    pub use engine_anim::{
        AnimationEvents, Animator3d, BoneAttachment, PlayMode, SpriteAnimator, SpriteSheet,
    };
    pub use engine_app::{App, AppArgs, AppExit, JobSettings, Plugin, Rng, Stage, request_exit};
    pub use engine_asset::{AssetRef, AssetServer};
    #[cfg(feature = "audio")]
    pub use engine_audio::{
        Audio, AudioBus, AudioBuses, AudioListener, AudioSettings, AudioSource, Ducking,
        PlayRequest,
    };
    #[cfg(feature = "physics3d")]
    pub use engine_camera::CameraFollow3d;
    pub use engine_command::{
        Access, Command, CommandAppExt, CommandContext, CommandError, Json, json,
    };
    pub use engine_diag::{engine_check, engine_check_no_entry, engine_debug_check, engine_ensure};
    pub use engine_ecs::{
        ChildOf, Children, Commands, Component, Entity, Name, Query, Res, ResMut, With, Without,
        World,
    };
    #[cfg(feature = "flow")]
    pub use engine_flow::{
        GameState, Persistent, SaveVersion, Saved, SceneChange, SceneFlow, SceneProgress,
    };
    pub use engine_graph::{KeyAny, KeyBool, KeyEntity, KeyFloat, KeyInt, KeyVec2};
    pub use engine_graphics::{
        AlphaMode3d, AmbientLight, Bloom2d, Camera2d, Camera3d, CameraFollow, CameraShake,
        CameraView2d, ClearColor, Color, DebugDraw, Decal3d, DirectionalLight, Fog3d, GltfScene,
        GpuParticles3d, ImageRect, Light2d, LightOccluder2d, LightProbeGrid3d, Lighting2d, Lod3d,
        LodLevel, MaskInteraction, Material3d, Mesh3d, MeshSource, NineSlice, PointLight,
        PostProcess3d, ReflectionProbe3d, Sky3d, SortingLayer, SortingLayers, SpotLight, Sprite,
        SpriteEffects, SpriteMask, SpriteMaterial, SpriteNormalMap, SurfaceShader3d, Viewport,
        Water3d,
    };
    pub use engine_input::{
        ActionMap, Actions, GamepadAxis, GamepadButton, Gamepads, InputCapture, KeyCode, Keys,
        Mouse, MouseButton, MouseButtons,
    };
    #[cfg(feature = "nav")]
    pub use engine_nav::{NavAgent, NavGrids};
    #[cfg(feature = "nav3d")]
    pub use engine_nav3d::{NavAgent3d, NavMesh3d, NavStatus3d};
    #[cfg(feature = "particles")]
    pub use engine_particles::{ParticleEffect, ParticleEmitter, ParticleEmitter3d, Trail3d};
    #[cfg(feature = "physics")]
    pub use engine_physics_2d::{
        CharacterController2d, Collider, Collision, CollisionEvents, Joint2d, JointKind,
        PhysicsWorld, RayFilter, Shape,
    };
    #[cfg(feature = "physics3d")]
    pub use engine_physics_3d::{
        CharacterController3d, Collider3d, Collision3d, CollisionEvents3d, Joint3d, Joint3dKind,
        MeshCollider3d, PhysicsMaterial3d, PhysicsWorld3d, RigidBody3d, Shape3d, Velocity3d,
    };
    pub use engine_reflect::Reflect;
    pub use engine_scene::{SceneAppExt, load_scene, save_scene};
    #[cfg(feature = "script")]
    pub use engine_script::Script;
    #[cfg(feature = "terrain")]
    pub use engine_terrain::{Terrain, TerrainLayer};
    #[cfg(feature = "tilemap")]
    pub use engine_tilemap::{TileLayer, TileLegend, Tilemap};
    pub use engine_time::Time;
    pub use engine_transform::{
        DVec2, DVec3, GlobalTransform, Interpolate, Quat, Transform, Vec2, Vec3,
    };
    #[cfg(feature = "tween")]
    pub use engine_tween::{Ease, Tween, TweenEvents, TweenTrack};
    #[cfg(feature = "ui")]
    pub use engine_ui::{UiContext, egui};
    #[cfg(feature = "ui")]
    pub use engine_widgets::{
        Localization, UiAlign, UiButton, UiDropdown, UiEdges, UiImage, UiLayout, UiNode, UiPanel,
        UiProgress, UiScale, UiScroll, UiSettings, UiSize, UiSlider, UiState, UiText, UiTextInput,
        UiToggle,
    };
    pub use tracing::{debug, error, info, trace, warn};
}

/// 기본 플러그인 묶음. 창 모드는 실제 시간, `--headless`는 프레임당 고정 1/60초로 돈다.
#[derive(Debug, Clone)]
pub struct DefaultPlugins {
    args: AppArgs,
    title: String,
    diagnostics: bool,
}

/// 에셋 폴더(또는 묶음)의 `icon.png`.
#[cfg(feature = "window")]
fn window_icon(assets: &std::path::Path) -> Option<(u32, u32, Vec<u8>)> {
    let bytes = engine_platform::fs::read_bytes(&assets.join("icon.png")).ok()?;
    engine_asset::decode_png(bytes)
        .map_err(|e| tracing::warn!(error = %e, "icon.png를 읽지 못했습니다"))
        .ok()
}

impl DefaultPlugins {
    /// 명령줄 인자로 기본 플러그인을 구성한다.
    #[must_use]
    pub fn new(args: AppArgs) -> Self {
        Self {
            args,
            title: "rustengine".to_owned(),
            diagnostics: true,
        }
    }

    /// 전역 로깅·크래시 핸들러를 설치하지 않는다 (테스트용).
    #[must_use]
    pub fn without_diagnostics(mut self) -> Self {
        self.diagnostics = false;
        self
    }

    /// 창 제목을 바꾼다.
    #[must_use]
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }
}

/// 켜진 기능(Cargo feature)의 플러그인을 넣는다. 순서가 시스템 실행 순서를 정한다.
#[cfg_attr(
    not(any(
        feature = "ai",
        feature = "anim",
        feature = "tilemap",
        feature = "particles",
        feature = "tween",
        feature = "terrain",
        feature = "nav3d",
        feature = "flow",
        feature = "nav",
        feature = "physics",
        feature = "physics3d",
        feature = "script",
        feature = "audio",
        feature = "net",
        feature = "ui"
    )),
    expect(
        unused_variables,
        reason = "기능이 하나도 켜지지 않은 빌드에서는 넣을 플러그인이 없다"
    )
)]
fn add_features(app: &mut App) {
    #[cfg(feature = "ai")]
    app.add_plugins(engine_ai::AiPlugin);
    #[cfg(feature = "anim")]
    app.add_plugins(engine_anim::AnimPlugin);
    #[cfg(feature = "tilemap")]
    app.add_plugins(engine_tilemap::TilemapPlugin);
    #[cfg(feature = "particles")]
    app.add_plugins(engine_particles::ParticlesPlugin);
    #[cfg(feature = "tween")]
    app.add_plugins(engine_tween::TweenPlugin);
    #[cfg(feature = "terrain")]
    app.add_plugins(engine_terrain::TerrainPlugin);
    #[cfg(feature = "nav3d")]
    app.add_plugins(engine_nav3d::Nav3dPlugin);
    #[cfg(feature = "flow")]
    app.add_plugins(engine_flow::FlowPlugin);
    #[cfg(feature = "nav")]
    app.add_plugins(engine_nav::NavPlugin);
    #[cfg(feature = "physics")]
    app.add_plugins(engine_physics_2d::PhysicsPlugin);
    #[cfg(feature = "physics3d")]
    app.add_plugins(engine_physics_3d::Physics3dPlugin);
    #[cfg(feature = "physics3d")]
    app.add_plugins(engine_camera::CameraPlugin);
    #[cfg(feature = "script")]
    app.add_plugins(engine_script::ScriptPlugin);
    #[cfg(feature = "audio")]
    app.add_plugins(engine_audio::AudioPlugin);
    #[cfg(feature = "net")]
    app.add_plugins(engine_net::NetPlugin);
    #[cfg(feature = "ui")]
    app.add_plugins(engine_widgets::WidgetsPlugin);
}

impl Plugin for DefaultPlugins {
    fn build(&self, app: &mut App) {
        let args = &self.args;
        let log_path = args.log_dir.join(format!(
            "run-{}.jsonl",
            engine_platform::clock::unix_millis()
        ));
        let config = LogConfig {
            filter: args
                .log_filter
                .clone()
                .unwrap_or_else(|| engine_diag::log::DEFAULT_FILTER.to_owned()),
            json_path: Some(log_path.clone()),
            ..LogConfig::default()
        };
        if self.diagnostics {
            if let Err(error) = engine_diag::init_logging(&config) {
                // 로깅이 실패했으므로 stderr에 직접 쓴다.
                let _ = writeln!(std::io::stderr(), "[engine] 로깅 초기화 실패: {error}");
            }
            let notify = cfg!(all(feature = "ship", feature = "window")) && !args.headless;
            engine_diag::install_crash_handler(args.crash_dir.clone(), notify);
        }

        let threads = app.set_threads(args.threads);
        tracing::info!(
            headless = args.headless,
            frames = ?args.frames,
            seed = args.seed,
            threads,
            log = %log_path.display(),
            "엔진 시작"
        );
        if engine_platform::pack::is_packed(&args.assets) {
            tracing::info!(assets = %args.assets.display(), "에셋 묶음에서 읽습니다");
        }
        if args.diagnose {
            let report = diagnose(args, threads);
            let _ = writeln!(std::io::stdout(), "{report}");
            // 콘솔이 없는 출시용 빌드에서도 볼 수 있게 파일로도 남긴다.
            let path = args
                .log_dir
                .parent()
                .unwrap_or(&args.log_dir)
                .join("diagnose.txt");
            if engine_platform::fs::write_output_file(&path, report.as_bytes()).is_ok() {
                let _ = writeln!(std::io::stdout(), "  → {}", path.display());
            }
            engine_app::request_exit(app.world_mut(), engine_app::AppExit::Success);
        }

        #[cfg(feature = "render")]
        app.insert_resource(engine_render::RenderPipeline {
            enabled: args.render_thread,
        });
        if args.paused
            && let Some(time) = app.world_mut().resource_mut::<Time>()
        {
            time.set_paused(true);
        }
        app.insert_resource(args.clone())
            .insert_resource(Rng::new(args.seed))
            .set_frame_limit(args.frames)
            .add_plugins(engine_scene::ScenePlugin)
            .add_plugins(engine_command::CommandPlugin)
            .add_plugins(engine_transform::TransformPlugin)
            .add_plugins(engine_input::InputPlugin)
            .add_plugins(engine_asset::AssetPlugin)
            .insert_resource(engine_scene::PrefabLoader(load_prefab_text))
            .add_plugins(prefab_reload::PrefabReloadPlugin)
            .add_plugins(engine_graphics::GraphicsPlugin)
            .add_plugins(engine_graph::GraphPlugin);
        add_features(app);
        app.add_plugins(engine_live::LivePlugin);
        #[cfg(all(feature = "remote", not(feature = "ship")))]
        app.add_plugins(engine_remote::RemotePlugin);
        #[cfg(any(not(feature = "remote"), feature = "ship"))]
        if args.remote.is_some() {
            tracing::warn!(
                "이 빌드에는 원격 제어가 없어 --remote를 무시합니다 (`remote` feature가 없거나 출시용 `ship` 빌드)"
            );
        }

        let headless = args.headless || args.diagnose || !cfg!(feature = "window");
        if headless && !args.headless && !args.diagnose {
            tracing::info!("이 빌드에는 창 기능(`window` feature)이 없어 헤드리스로 실행합니다");
        }
        if headless {
            app.set_clock(ClockMode::Fixed(Time::DEFAULT_FIXED_STEP));
            if args.offscreen && !args.diagnose {
                Self::add_offscreen(app, args.size);
            }
        }
        #[cfg(feature = "window")]
        if !headless {
            #[cfg(feature = "ship")]
            app.insert_resource(engine_app::FatalDialogs);
            self.add_presentation(app);
        }
    }
}

/// 실행 환경 보고서 (`--diagnose`): 운영체제, 폴더, GPU 어댑터.
fn diagnose(args: &AppArgs, threads: usize) -> String {
    let mut rows = vec![
        "실행 환경".to_owned(),
        format!("  운영체제: {}", engine_platform::host::describe_os()),
        format!("  작업 스레드: {threads}"),
    ];
    if let Some(dir) = engine_platform::fs::exe_dir() {
        rows.push(format!("  실행 파일 폴더: {}", dir.display()));
    }
    let assets = if engine_platform::pack::is_packed(&args.assets) {
        "묶음"
    } else if engine_platform::fs::is_dir(&args.assets) {
        "폴더"
    } else {
        "없음"
    };
    rows.push(format!("  에셋: {} ({assets})", args.assets.display()));
    let saved = args.log_dir.parent().unwrap_or(&args.log_dir);
    let writable = if engine_platform::host::writable_dir(saved) {
        "쓰기 가능"
    } else {
        "쓸 수 없음"
    };
    rows.push(format!("  저장 폴더: {} ({writable})", saved.display()));
    if let Some(want) = &args.gpu {
        rows.push(format!("  GPU 조건 (--gpu): {want}"));
    }
    #[cfg(feature = "render")]
    {
        let adapters = engine_render::adapters();
        rows.push("  GPU 어댑터 (시도 순서):".to_owned());
        if adapters.is_empty() {
            rows.push("    (없음)".to_owned());
        }
        for (index, a) in adapters.iter().enumerate() {
            let software = if a.software { " [소프트웨어]" } else { "" };
            let lacking = if a.full { "" } else { " [기능 부족]" };
            rows.push(format!(
                "    {}. {} — {}, {}, 드라이버 {}, 최대 텍스처 {}{software}{lacking}",
                index + 1,
                a.name,
                a.backend,
                a.kind,
                if a.driver.is_empty() { "?" } else { &a.driver },
                a.max_texture
            ));
        }
    }
    rows.join("\n")
}

/// 프리팹 파일 텍스트를 UID로 먼저, 없으면 경로로 찾는다.
fn load_prefab_text(
    world: &engine_ecs::World,
    source: &engine_scene::PrefabRef,
) -> Result<String, String> {
    let server = world
        .resource::<engine_asset::AssetServer>()
        .ok_or_else(|| "AssetServer가 없습니다".to_owned())?;
    let index = server.index();
    let path = source
        .uid
        .as_deref()
        .and_then(|uid| index.by_uid(uid))
        .map_or(source.path.as_str(), |entry| entry.path.as_str());
    engine_platform::fs::read_text(&server.path(path)).map_err(|e| format!("{path}: {e}"))
}

impl DefaultPlugins {
    /// 창 모드 전용 플러그인 (창, 렌더). 해당 기능이 빠진 빌드에서는 코드 자체가 없다.
    #[cfg(feature = "window")]
    fn add_presentation(&self, app: &mut App) {
        app.set_clock(ClockMode::Real)
            .add_plugins(engine_window::WindowPlugin {
                settings: engine_window::WindowSettings {
                    title: self.title.clone(),
                    width: self.args.size.0,
                    height: self.args.size.1,
                    icon: window_icon(&self.args.assets),
                    fullscreen: self.args.fullscreen,
                },
            });
        engine_command::CommandAppExt::register_command::<window_mode::WindowModeCommand>(app);
        #[cfg(feature = "render")]
        app.add_plugins(engine_render::RenderPlugin::default());
        #[cfg(feature = "ui")]
        app.add_plugins(engine_ui::UiPlugin);
        #[cfg(all(feature = "devtools", not(feature = "ship")))]
        app.add_plugins(engine_devtools::DevtoolsPlugin);
    }

    /// 헤드리스 오프스크린 렌더 (스크린숏용).
    #[cfg(feature = "render")]
    fn add_offscreen(app: &mut App, (width, height): (u32, u32)) {
        app.add_plugins(engine_render::RenderPlugin {
            target: engine_render::RenderTarget::Offscreen { width, height },
        });
        #[cfg(feature = "ui")]
        app.insert_resource(engine_ui::OffscreenUi { width, height })
            .add_plugins(engine_ui::UiPlugin);
        #[cfg(all(feature = "devtools", not(feature = "ship")))]
        app.add_plugins(engine_devtools::DevtoolsPlugin);
    }

    #[cfg(not(feature = "render"))]
    fn add_offscreen(_app: &mut App, _size: (u32, u32)) {
        tracing::warn!("이 빌드에는 렌더 기능(`render` feature)이 없어 --offscreen을 무시합니다");
    }
}
