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
    DebugDrawCommand, DebugDrawShape, GpuAdapter, GpuInfo, LoseDeviceRequest, MaterialReport,
    PassReport, RenderGpu, RenderGraph, RenderGraphReport, RenderInterpolation, RenderLayers,
    RenderLoseDevice, RenderMaterials, RenderPipeline, RenderPipelineCommand, RenderProbeBake,
    RenderScreenshot, RendererAvailable, ScreenshotRequest,
};
pub use debug_draw::{DebugDraw, DebugShape};
pub use gltf::{
    ChannelPath, GltfAnimation, GltfChannel, GltfError, GltfImage, GltfMaterial, GltfModel,
    GltfNode, GltfNodes, GltfPart, GltfScene, GltfSkin, SkinnedMesh, parse_gltf,
};
pub use three::{
    AlphaMode3d, AmbientLight, Billboard3d, Billboards3d, Camera3d, Decal3d, DirectionalLight,
    Fog3d, GeneratedMesh, GeneratedMeshes, GpuParticles3d, LightProbeGrid3d, Lod3d, LodLevel,
    Material3d, Mesh3d, MeshData, MeshError, MeshParticle3d, MeshSource, PointLight, PostProcess3d,
    ReflectionProbe3d, Sky3d, SpotLight, SurfaceShader3d, Water3d,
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
    /// `LightOccluder2d` 뒤에 그림자를 만든다
    pub shadows: bool,
    /// 노멀맵 스프라이트가 받을 빛의 높이 (월드 단위, 낮을수록 비스듬히)
    pub height: f32,
}

impl Default for Light2d {
    fn default() -> Self {
        Self {
            color: Color::WHITE,
            intensity: 1.0,
            radius: 120.0,
            shadows: false,
            height: 40.0,
        }
    }
}

/// 빛을 가리는 상자 또는 볼록 다각형 (엔티티 위치·회전·크기 기준). `Light2d.shadows`인 빛에 그림자를 만든다.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
#[reflect(default)]
pub struct LightOccluder2d {
    /// 상자 크기 (월드 단위, `points`가 비었을 때)
    pub size: Vec2,
    /// 볼록 다각형 꼭짓점 (엔티티 기준, 비면 `size` 상자)
    pub points: Vec<Vec2>,
}

impl Default for LightOccluder2d {
    fn default() -> Self {
        Self {
            size: Vec2::splat(16.0),
            points: Vec::new(),
        }
    }
}

impl LightOccluder2d {
    /// 볼록 다각형 가림막.
    #[must_use]
    pub fn polygon(points: Vec<Vec2>) -> Self {
        Self {
            points,
            ..Self::default()
        }
    }

    /// 엔티티 기준 꼭짓점 (상자면 네 모서리).
    #[must_use]
    pub fn corners(&self) -> Vec<Vec2> {
        if self.points.len() >= 3 {
            return self.points.clone();
        }
        let h = self.size * 0.5;
        vec![
            Vec2::new(-h.x, -h.y),
            Vec2::new(h.x, -h.y),
            Vec2::new(h.x, h.y),
            Vec2::new(-h.x, h.y),
        ]
    }
}

/// 노멀맵: 같은 엔티티 `Sprite`와 같은 모양의 이미지(`.meta`의 `srgb: false`). 2D 조명을 면 방향으로 받는다.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct SpriteNormalMap {
    /// 노멀맵 이미지 (빨강 = 오른쪽, 초록 = 위)
    pub image: AssetRef,
}

/// 2D 블룸 (화면 카메라 엔티티에): 문턱보다 밝은 곳이 번진다.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Bloom2d {
    /// 번짐 세기
    pub intensity: f32,
    /// 이 밝기(0~1, 가장 밝은 채널)부터 번진다
    pub threshold: f32,
}

impl Default for Bloom2d {
    fn default() -> Self {
        Self {
            intensity: 0.6,
            threshold: 0.75,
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
    /// 정렬 레이어 이름 (`SortingLayers`, 비면 "default")
    pub layer: String,
    /// 같은 레이어 안 순서 (큰 것이 앞, 그다음 y 정렬·z)
    pub order: i32,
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
            layer: String::new(),
            order: 0,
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
    /// 정렬 레이어 이름 (비면 "default")
    pub layer: String,
    /// 레이어 안 순서
    pub order: i32,
}

/// 마스크와 어떻게 겹쳐 보일지.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MaskInteraction {
    /// 마스크와 상관없이 보인다
    #[default]
    None,
    /// 마스크 안에서만 보인다
    Inside,
    /// 마스크 밖에서만 보인다
    Outside,
}

/// 스프라이트 내장 효과: 번쩍임·외곽선·디졸브·발광(조명 제외)·마스크.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct SpriteEffects {
    /// 번쩍임 세기 (0~1, `flash_color`로 섞는다)
    pub flash: f32,
    /// 번쩍임 색
    pub flash_color: Color,
    /// 외곽선 두께 (이미지 픽셀, 0 = 끔, 스프라이트 사각형 안의 투명한 가장자리에 그린다)
    pub outline: f32,
    /// 외곽선 색
    pub outline_color: Color,
    /// 디졸브 (0 = 그대로, 1 = 다 사라짐)
    pub dissolve: f32,
    /// 디졸브 경계 색
    pub dissolve_edge: Color,
    /// 2D 조명을 받지 않고 원래 밝기로 그린다 (조명 뒤에 그려서 같은 레이어의 다른 스프라이트보다 위)
    pub emissive: bool,
    /// 스프라이트 마스크와 겹침
    pub mask: MaskInteraction,
}

impl Default for SpriteEffects {
    fn default() -> Self {
        Self {
            flash: 0.0,
            flash_color: Color::WHITE,
            outline: 0.0,
            outline_color: Color::WHITE,
            dissolve: 0.0,
            dissolve_edge: Color::rgba(1.0, 0.6, 0.2, 1.0),
            emissive: false,
            mask: MaskInteraction::None,
        }
    }
}

/// 사용자 셰이더 머티리얼: WGSL 파일의 `fn material(m: MaterialInput) -> vec4<f32>`로 스프라이트 색을 정한다.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct SpriteMaterial {
    /// 셰이더 (`*.wgsl`)
    pub shader: AssetRef,
    /// 셰이더에 넘길 값 8개 (`m.params0`, `m.params1`)
    pub params: Vec<f32>,
}

/// 스프라이트 마스크: 같은 엔티티의 `Sprite` 모양(알파 0.5 이상)을 그리지 않고 마스크로 쓴다.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct SpriteMask;

/// 월드 화면을 덮는 색 (씬 전환 페이드). 게임 UI는 그 위에 그려지고, `alpha` 0이면 그리지 않는다.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ScreenFade {
    /// 색
    pub color: Color,
    /// 0 = 안 보임, 1 = 다 덮음
    pub alpha: f32,
}

/// 정렬 레이어 하나: 이름과 y 정렬 여부.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SortingLayer {
    /// 이름
    pub name: String,
    /// 이 레이어 안에서는 아래(y가 작은) 것을 앞에 그린다
    pub y_sort: bool,
}

/// 정렬 레이어 목록 (앞의 것부터 그린다). 스프라이트는 레이어 → `order` → y 정렬 → z 순.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SortingLayers {
    /// 그리는 순서대로
    pub layers: Vec<SortingLayer>,
}

impl Default for SortingLayers {
    fn default() -> Self {
        Self::new(["background", "default", "foreground"])
    }
}

impl SortingLayers {
    /// 이름 목록으로 (y 정렬 없음).
    #[must_use]
    pub fn new<I: IntoIterator<Item = S>, S: Into<String>>(names: I) -> Self {
        Self {
            layers: names
                .into_iter()
                .map(|n| SortingLayer {
                    name: n.into(),
                    y_sort: false,
                })
                .collect(),
        }
    }

    /// 레이어를 `before` 앞에 넣는다 (`before`가 없으면 맨 뒤).
    #[must_use]
    pub fn with(mut self, name: &str, y_sort: bool, before: Option<&str>) -> Self {
        self.layers.retain(|l| l.name != name);
        let at = before
            .and_then(|b| self.layers.iter().position(|l| l.name == b))
            .unwrap_or(self.layers.len());
        self.layers.insert(
            at,
            SortingLayer {
                name: name.to_owned(),
                y_sort,
            },
        );
        self
    }

    /// 이름의 그리기 순번과 y 정렬 여부. 비었거나 모르는 이름은 "default".
    #[must_use]
    pub fn find(&self, name: &str) -> Option<(usize, bool)> {
        let name = if name.is_empty() { "default" } else { name };
        self.layers
            .iter()
            .position(|l| l.name == name)
            .map(|i| (i, self.layers[i].y_sort))
    }

    /// 스프라이트의 정렬 열쇠.
    #[must_use]
    pub fn key(&self, layer: &str, order: i32, position: glam::DVec3) -> SortKey {
        let (index, y_sort) = self
            .find(layer)
            .or_else(|| self.find("default"))
            .unwrap_or((0, false));
        #[expect(clippy::cast_possible_truncation, reason = "그리기 순서용")]
        let (y, z) = (position.y as f32, position.z as f32);
        SortKey {
            layer: u16::try_from(index).unwrap_or(u16::MAX),
            order,
            y: if y_sort { -y } else { 0.0 },
            z,
        }
    }
}

/// 그리기 순서 (작은 것부터 그린다): 레이어 → order → y 정렬 → z.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SortKey {
    /// 레이어 순번
    pub layer: u16,
    /// 레이어 안 순서
    pub order: i32,
    /// y 정렬 레이어면 -y, 아니면 0
    pub y: f32,
    /// 깊이
    pub z: f32,
}

impl SortKey {
    /// 전체 순서 비교.
    #[must_use]
    pub fn draw_cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.layer
            .cmp(&other.layer)
            .then(self.order.cmp(&other.order))
            .then(self.y.total_cmp(&other.y))
            .then(self.z.total_cmp(&other.z))
    }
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
    /// 픽셀 퍼펙트 기준 해상도 (0 = 끔): 화면에 들어가는 가장 큰 정수 배율을 쓰고 위치를 월드 1단위에 맞춘다
    pub resolution: Vec2,
}

impl Camera2d {
    /// 실제로 쓰는 물리 픽셀 배율: `zoom` × 화면 배율 (픽셀 퍼펙트면 정수).
    #[must_use]
    pub fn effective_zoom(&self, viewport: Viewport) -> f32 {
        if self.resolution.x > 0.0 && self.resolution.y > 0.0 {
            let fit = (viewport.size() / self.resolution).min_element().floor();
            fit.max(1.0)
        } else {
            self.zoom.max(1e-4) * viewport.scale.max(1e-4)
        }
    }
}

impl Default for Camera2d {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            order: 0,
            pixel_snap: false,
            resolution: Vec2::ZERO,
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
            .insert_resource(SortingLayers::default())
            .insert_resource(ScreenFade::default())
            .register_command::<RenderLayers>()
            .register_command::<RenderInterpolation>()
            .register_component::<CameraFollow>()
            .register_component::<CameraShake>()
            .register_command::<CameraStatus>()
            .register_command::<CameraShakeCommand>()
            .add_systems(Stage::PostUpdate, camera::follow_cameras)
            .add_systems(Stage::PostUpdate, camera::shake_cameras)
            .add_systems(Stage::PostUpdate, camera::update_view)
            .add_systems(Stage::First, clear_batches)
            .register_component::<Sprite>()
            .register_component::<SpriteEffects>()
            .register_component::<SpriteMaterial>()
            .register_component::<SpriteMask>()
            .register_command::<RenderMaterials>()
            .register_component::<Camera2d>()
            .register_component::<Light2d>()
            .register_component::<LightOccluder2d>()
            .register_component::<SpriteNormalMap>()
            .register_component::<Bloom2d>()
            .register_component::<Lighting2d>()
            .register_component::<Camera3d>()
            .register_component::<Mesh3d>()
            .register_component::<Material3d>()
            .register_component::<SurfaceShader3d>()
            .register_component::<DirectionalLight>()
            .register_component::<PointLight>()
            .register_component::<SpotLight>()
            .register_component::<Sky3d>()
            .register_component::<Fog3d>()
            .register_component::<Lod3d>()
            .register_component::<Decal3d>()
            .register_component::<ReflectionProbe3d>()
            .register_component::<GpuParticles3d>()
            .register_component::<Water3d>()
            .register_component::<LightProbeGrid3d>()
            .register_component::<PostProcess3d>()
            .insert_resource(Billboards3d::default())
            .insert_resource(GeneratedMeshes::default())
            .register_component::<AmbientLight>()
            .register_component::<GltfScene>()
            .insert_resource(engine_asset::Assets::<GltfModel>::default())
            .add_systems(Stage::Update, gltf::expand_gltf_scenes)
            .register_command::<DebugDrawCommand>()
            .register_command::<RenderGraph>()
            .register_command::<RenderScreenshot>()
            .register_command::<RenderGpu>()
            .register_command::<RenderLoseDevice>()
            .register_command::<RenderProbeBake>()
            .register_command::<RenderPipelineCommand>()
            .add_systems(Stage::Last, age_debug_shapes);
    }
}

fn clear_batches(mut batches: ResMut<SpriteBatches>, mut boards: ResMut<Billboards3d>) {
    batches.batches.clear();
    boards.items.clear();
    boards.meshes.clear();
}

fn age_debug_shapes(time: Res<Time>, mut draw: ResMut<DebugDraw>) {
    draw.age(time.delta_secs());
}

#[cfg(test)]
mod tests {
    use glam::{DVec3, Vec2};

    use crate::{Camera2d, SortingLayers, Viewport};

    #[test]
    fn sorting_goes_layer_then_order_then_lower_y_in_front_on_y_sort_layers() {
        let layers = SortingLayers::default().with("actors", true, Some("foreground"));
        let key = |layer: &str, order, y| layers.key(layer, order, DVec3::new(0.0, y, 0.0));
        let behind = key("actors", 0, 50.0);
        let front = key("actors", 0, -50.0);
        assert!(behind.draw_cmp(&front).is_lt());
        assert!(key("foreground", -5, 0.0).draw_cmp(&front).is_gt());
        assert!(key("default", 9, -999.0).draw_cmp(&behind).is_lt());
        assert!(
            key("default", 1, 0.0)
                .draw_cmp(&key("default", 0, 0.0))
                .is_gt()
        );
        assert_eq!(key("nope", 0, 0.0), key("", 0, 0.0));
    }

    #[test]
    fn pixel_perfect_zoom_is_largest_integer_that_fits() {
        let camera = Camera2d {
            resolution: Vec2::new(320.0, 180.0),
            ..Camera2d::default()
        };
        let zoom = |width, height| {
            camera.effective_zoom(Viewport {
                width,
                height,
                scale: 1.0,
            })
        };
        assert!((zoom(1280, 720) - 4.0).abs() < f32::EPSILON);
        assert!((zoom(1300, 700) - 3.0).abs() < f32::EPSILON);
        assert!((zoom(200, 100) - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn retina_window_shows_same_world_area_as_scale_one() {
        let camera = Camera2d {
            zoom: 3.0,
            ..Camera2d::default()
        };
        let visible = |width, height, scale| {
            let viewport = Viewport {
                width,
                height,
                scale,
            };
            viewport.size() / camera.effective_zoom(viewport)
        };
        assert_eq!(visible(2560, 1440, 2.0), visible(1280, 720, 1.0));
    }
}
