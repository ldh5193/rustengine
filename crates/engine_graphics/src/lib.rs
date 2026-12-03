//! 그리기 데이터: 스프라이트, 카메라, 색, 디버그 그리기 (GPU 코드 없음, 그리는 일은 `engine_render`).

mod camera;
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

pub use camera::{
    CameraFollow, CameraShake, CameraShakeCommand, CameraStatus, CameraView2d, FollowCache,
    Viewport,
};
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

/// 선형 RGBA 색, 각 성분 0..1. sRGB 색은 [`Color::srgb`] / [`Color::hex`]로 만든다.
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

/// 이미지 안의 사각형 영역 (픽셀, 왼쪽 위 기준). 크기가 0이면 이미지 전체.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct ImageRect {
    /// 왼쪽 (픽셀)
    pub x: f32,
    /// 위 (픽셀)
    pub y: f32,
    /// 너비 (픽셀)
    pub w: f32,
    /// 높이 (픽셀)
    pub h: f32,
}

impl ImageRect {
    /// 영역.
    #[must_use]
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    /// 이미지 전체를 뜻하는지 (크기 0).
    #[must_use]
    pub fn is_full(&self) -> bool {
        self.w <= 0.0 || self.h <= 0.0
    }
}

/// 9-슬라이스 테두리 (이미지 픽셀). 테두리는 늘리지 않고 가운데만 늘린다. 모두 0이면 끔.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct NineSlice {
    /// 왼쪽
    pub left: f32,
    /// 오른쪽
    pub right: f32,
    /// 위
    pub top: f32,
    /// 아래
    pub bottom: f32,
}

impl NineSlice {
    /// 네 변이 같은 테두리.
    #[must_use]
    pub const fn uniform(border: f32) -> Self {
        Self {
            left: border,
            right: border,
            top: border,
            bottom: border,
        }
    }

    /// 켜져 있는지.
    #[must_use]
    pub fn is_on(&self) -> bool {
        self.left > 0.0 || self.right > 0.0 || self.top > 0.0 || self.bottom > 0.0
    }
}

/// 2D 점광원: 반지름 안을 부드럽게 밝힌다. 장면에 `Lighting2d`가 있을 때만 쓰인다.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Light2d {
    /// 색 (선형)
    pub color: Color,
    /// 세기 (1 = 가운데가 색 그대로)
    pub intensity: f32,
    /// 반지름 (월드 단위)
    pub radius: f32,
}

impl Default for Light2d {
    fn default() -> Self {
        Self {
            color: Color::WHITE,
            intensity: 1.0,
            radius: 120.0,
        }
    }
}

/// 2D 조명 켜기: 화면(스프라이트·타일·배경)에 `ambient` + 모든 `Light2d`의 빛을 곱한다. 게임 UI는 그대로.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Lighting2d {
    /// 환경광 (빛이 닿지 않는 곳의 밝기)
    pub ambient: Color,
}

impl Default for Lighting2d {
    fn default() -> Self {
        Self {
            ambient: Color::rgba(0.15, 0.15, 0.2, 1.0),
        }
    }
}

/// 2D 스프라이트: 사각형 하나를 색 또는 이미지로 그린다. `Transform.translation.z`가 클수록 앞.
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
    /// 그릴 이미지 영역 (아틀라스 프레임). 크기 0 = 이미지 전체
    pub rect: ImageRect,
    /// 9-슬라이스 테두리 (패널·버튼 배경을 늘릴 때)
    pub slice: NineSlice,
}

impl Default for Sprite {
    fn default() -> Self {
        Self {
            color: Color::WHITE,
            size: Vec2::splat(32.0),
            image: None,
            flip_x: false,
            anchor: Vec2::splat(0.5),
            rect: ImageRect::default(),
            slice: NineSlice::default(),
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

    /// 이미지 스프라이트 (크기는 이미지 크기, 경로는 에셋 폴더 기준).
    #[must_use]
    pub fn image(path: impl Into<String>) -> Self {
        Self {
            image: Some(AssetRef::path(path)),
            size: Vec2::ZERO,
            ..Self::default()
        }
    }
}

/// 미리 만든 스프라이트 묶음의 한 칸 (묶음 원점 기준).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BatchSprite {
    /// 가운데 (월드 단위, 묶음 원점 기준)
    pub center: Vec2,
    /// 크기 (월드 단위)
    pub size: Vec2,
    /// 이미지 영역 (픽셀)
    pub rect: ImageRect,
    /// 곱할 색
    pub color: Color,
}

/// 미리 만든 스프라이트 조각 하나 (타일맵 청크 등). 렌더러는 `revision`이 바뀔 때만 GPU에 다시 올린다.
#[derive(Debug, Clone)]
pub struct BatchChunk {
    /// 프레임 사이에 바뀌지 않는 열쇠
    pub key: u64,
    /// 내용이 바뀔 때마다 올리는 번호
    pub revision: u64,
    /// 칸들
    pub sprites: std::sync::Arc<[BatchSprite]>,
    /// 원점 기준 경계 (최소, 최대) — 화면 밖 조각은 그리지 않는다
    pub bounds: [Vec2; 2],
}

/// 같은 이미지·원점을 쓰는 조각 묶음 (타일맵 층 하나).
#[derive(Debug, Clone)]
pub struct SpriteBatch {
    /// 원점 (월드). `z`는 스프라이트와 같은 그리기 순서
    pub origin: glam::DVec3,
    /// 이미지 (없으면 단색)
    pub image: Option<AssetRef>,
    /// 조각들
    pub chunks: std::sync::Arc<[BatchChunk]>,
}

/// 이번 프레임에 그릴 스프라이트 묶음 (매 프레임 `First`에서 비운다).
#[derive(Debug, Default)]
pub struct SpriteBatches {
    /// 묶음들
    pub batches: Vec<SpriteBatch>,
}

/// 2D 카메라 (직교 투영). 여럿이면 `order`가 가장 큰 것을 쓴다.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Camera2d {
    /// 확대 배율 (1 = 월드 1단위가 1픽셀, 2 = 2픽셀)
    pub zoom: f32,
    /// 여러 카메라 중 우선순위 (큰 것이 화면을 그림)
    pub order: i32,
    /// 화면 중심을 월드 `1/zoom` 단위로 맞춰 확대한 픽셀 아트가 떨리지 않게 한다
    pub pixel_snap: bool,
}

impl Default for Camera2d {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            order: 0,
            pixel_snap: false,
        }
    }
}

/// 그리기 데이터 기능: 컴포넌트 등록, 디버그 그리기 수명 관리, `debug.draw`·`render.screenshot` 명령.
#[derive(Debug, Clone, Copy, Default)]
pub struct GraphicsPlugin;

impl Plugin for GraphicsPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(ClearColor::default())
            .insert_resource(DebugDraw::default())
            .insert_resource(SpriteBatches::default())
            .insert_resource(Viewport::default())
            .insert_resource(CameraView2d::default())
            .register_component::<CameraFollow>()
            .register_component::<CameraShake>()
            .register_command::<CameraStatus>()
            .register_command::<CameraShakeCommand>()
            .add_systems(Stage::PostUpdate, camera::follow_cameras)
            .add_systems(Stage::PostUpdate, camera::shake_cameras)
            .add_systems(Stage::PostUpdate, camera::update_view)
            .add_systems(Stage::First, clear_batches)
            .register_component::<Sprite>()
            .register_component::<Camera2d>()
            .register_component::<Light2d>()
            .register_component::<Lighting2d>()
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

fn clear_batches(mut batches: ResMut<SpriteBatches>) {
    batches.batches.clear();
}

fn age_debug_shapes(time: Res<Time>, mut draw: ResMut<DebugDraw>) {
    draw.age(time.delta_secs());
}
