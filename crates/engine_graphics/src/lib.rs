//! 그리기 데이터: 스프라이트, 카메라, 색, 디버그 그리기. **GPU 코드는 없다** — 그리는 일은 `engine_render`가 한다.
//!
//! 이렇게 나눈 이유: 데디케이티드 서버 빌드(창·GPU 없음)에서도 같은 씬 파일(스프라이트 포함)을
//! 읽고 저장할 수 있어야 하고, AI가 `component.set`으로 `Sprite.color`를 바꿀 수 있어야 하기 때문이다.
//!
//! | rustengine | UE |
//! |---|---|
//! | [`Sprite`] | `UPaperSpriteComponent` (`Paper2D`) |
//! | [`Camera2d`] | `UCameraComponent` (Orthographic) |
//! | [`DebugDraw`] | `DrawDebugLine` / `DrawDebugBox` / `DrawDebugCircle` |
//! | [`Camera3d`], [`Mesh3d`], [`Material3d`], 광원 (M9) | 카메라, `StaticMesh`, 머티리얼, 라이트 |
//!
//! 좌표: 월드 단위 1 = 줌 1에서 화면 1픽셀. y는 위가 +.

mod commands;
mod debug_draw;
mod gltf;
mod three;

use engine_app::{App, Plugin, Stage};
use engine_asset::AssetRef;
use engine_command::CommandAppExt;
use engine_ecs::{Component, Res, ResMut};
use engine_reflect::Reflect;
use engine_scene::SceneAppExt;
use engine_time::Time;
pub use glam::Vec2;

pub use commands::{
    DebugDrawCommand, DebugDrawShape, PassReport, RenderGraph, RenderGraphReport, RenderPipeline,
    RenderPipelineCommand, RenderScreenshot, RendererAvailable, ScreenshotRequest,
};
pub use debug_draw::{DebugDraw, DebugShape};
pub use gltf::{GltfImage, GltfMaterial, GltfModel, GltfNode, GltfPart, GltfScene, parse_gltf};
pub use three::{
    AmbientLight, Camera3d, DirectionalLight, Material3d, Mesh3d, MeshData, MeshError, MeshSource,
    PointLight,
};

/// 선형(linear) RGBA 색, 각 성분 0..1. 셰이더가 받는 값 그대로다.
///
/// 포토샵·웹의 색(sRGB)을 쓰려면 [`Color::srgb`] / [`Color::hex`]로 만든다 — 같은 숫자라도
/// sRGB 0.5는 선형 0.21이다 (모니터 감마). UE의 `FLinearColor` vs `FColor`와 같은 구분.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Color {
    /// 빨강 (선형)
    pub r: f32,
    /// 초록 (선형)
    pub g: f32,
    /// 파랑 (선형)
    pub b: f32,
    /// 불투명도 (1 = 불투명)
    pub a: f32,
}

impl Default for Color {
    fn default() -> Self {
        Self::WHITE
    }
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

impl Color {
    /// 흰색.
    pub const WHITE: Self = Self::rgba(1.0, 1.0, 1.0, 1.0);
    /// 검정.
    pub const BLACK: Self = Self::rgba(0.0, 0.0, 0.0, 1.0);
    /// 빨강.
    pub const RED: Self = Self::rgba(1.0, 0.0, 0.0, 1.0);
    /// 초록.
    pub const GREEN: Self = Self::rgba(0.0, 1.0, 0.0, 1.0);
    /// 파랑.
    pub const BLUE: Self = Self::rgba(0.0, 0.0, 1.0, 1.0);
    /// 노랑.
    pub const YELLOW: Self = Self::rgba(1.0, 1.0, 0.0, 1.0);
    /// 자홍 (텍스처를 찾지 못했을 때 표시).
    pub const MAGENTA: Self = Self::rgba(1.0, 0.0, 1.0, 1.0);

    /// 선형 RGBA.
    #[must_use]
    pub const fn rgba(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    /// sRGB(화면에 보이는 색, 0..1)에서 만든다.
    #[must_use]
    pub fn srgb(r: f32, g: f32, b: f32) -> Self {
        Self::rgba(srgb_to_linear(r), srgb_to_linear(g), srgb_to_linear(b), 1.0)
    }

    /// `0xRRGGBB` sRGB 16진수에서 만든다.
    #[must_use]
    pub fn hex(rgb: u32) -> Self {
        let channel =
            |shift: u32| f32::from(u8::try_from((rgb >> shift) & 0xff).unwrap_or(0)) / 255.0;
        Self::srgb(channel(16), channel(8), channel(0))
    }

    /// 불투명도를 바꾼 사본.
    #[must_use]
    pub fn with_alpha(mut self, a: f32) -> Self {
        self.a = a;
        self
    }

    /// `[r, g, b, a]`.
    #[must_use]
    pub fn to_array(self) -> [f32; 4] {
        [self.r, self.g, self.b, self.a]
    }
}

/// 화면을 지울 색 리소스.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClearColor(pub Color);

impl Default for ClearColor {
    fn default() -> Self {
        Self(Color::rgba(0.02, 0.02, 0.035, 1.0))
    }
}

/// 2D 스프라이트: 사각형 하나를 색 또는 이미지로 그린다. `Transform`과 함께 붙인다.
///
/// 그리는 순서는 `Transform.translation.z`가 작은 것부터 (z가 클수록 앞).
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct Sprite {
    /// 곱할 색 (이미지가 없으면 이 색으로 채움)
    pub color: Color,
    /// 크기 (월드 단위). 0이면 이미지 크기 그대로
    pub size: Vec2,
    /// 이미지 (UID + 경로, PNG). 없으면 단색
    pub image: Option<AssetRef>,
    /// 좌우 뒤집기
    pub flip_x: bool,
    /// 기준점 (0,0 = 왼쪽 아래, 0.5,0.5 = 가운데)
    pub anchor: Vec2,
}

impl Default for Sprite {
    fn default() -> Self {
        Self {
            color: Color::WHITE,
            size: Vec2::splat(32.0),
            image: None,
            flip_x: false,
            anchor: Vec2::splat(0.5),
        }
    }
}

impl Sprite {
    /// 단색 사각형.
    #[must_use]
    pub fn color(color: Color, size: Vec2) -> Self {
        Self {
            color,
            size,
            ..Self::default()
        }
    }

    /// 이미지 스프라이트 (크기는 이미지 크기). 경로는 에셋 폴더 기준 — UID는 로드할 때 찾는다.
    #[must_use]
    pub fn image(path: impl Into<String>) -> Self {
        Self {
            image: Some(AssetRef::path(path)),
            size: Vec2::ZERO,
            ..Self::default()
        }
    }
}

/// 2D 카메라 (직교 투영). `Transform`의 위치가 화면 가운데가 된다. 여럿이면 `order`가 가장 큰 것을 쓴다.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Camera2d {
    /// 확대 배율 (1 = 월드 1단위가 1픽셀, 2 = 2픽셀)
    pub zoom: f32,
    /// 여러 카메라 중 우선순위 (큰 것이 화면을 그림)
    pub order: i32,
}

impl Default for Camera2d {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            order: 0,
        }
    }
}

/// 그리기 데이터 기능: 컴포넌트를 씬에 등록하고, 디버그 그리기 수명 관리와 `debug.draw`·`render.screenshot` 명령을 넣는다.
#[derive(Debug, Clone, Copy, Default)]
pub struct GraphicsPlugin;

impl Plugin for GraphicsPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(ClearColor::default())
            .insert_resource(DebugDraw::default())
            .register_component::<Sprite>()
            .register_component::<Camera2d>()
            .register_component::<Camera3d>()
            .register_component::<Mesh3d>()
            .register_component::<Material3d>()
            .register_component::<DirectionalLight>()
            .register_component::<PointLight>()
            .register_component::<AmbientLight>()
            .register_component::<GltfScene>()
            .insert_resource(engine_asset::Assets::<GltfModel>::default())
            .add_systems(Stage::Update, gltf::expand_gltf_scenes)
            .register_command::<DebugDrawCommand>()
            .register_command::<RenderGraph>()
            .register_command::<RenderScreenshot>()
            .register_command::<RenderPipelineCommand>()
            .add_systems(Stage::Last, age_debug_shapes);
    }
}

/// 프레임 끝: 수명이 다한 디버그 도형을 지운다 (그리기는 그 전에 끝났다).
fn age_debug_shapes(time: Res<Time>, mut draw: ResMut<DebugDraw>) {
    draw.age(time.delta_secs());
}
