//! 그리기 관련 명령: 디버그 도형, 스크린숏.

use std::path::PathBuf;

use engine_command::{
    Access, Command, CommandBarrier, CommandContext, CommandError, Json, codes, json,
};
use engine_reflect::Reflect;
use glam::DVec2;

use crate::{Color, DebugDraw, DebugShape, SortingLayers};

/// 디버그 도형 종류.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub enum DebugDrawShape {
    /// 선분: `x`,`y` → `x2`,`y2`
    #[default]
    Line,
    /// 사각형: 가운데 `x`,`y`, 크기 `w`,`h`
    Rect,
    /// 원: 가운데 `x`,`y`, 반지름 `r`
    Circle,
}

/// 월드 좌표에 디버그 도형을 그린다 (선·사각형·원).
#[derive(Reflect, Default)]
pub struct DebugDrawCommand {
    /// `Line`, `Rect`, `Circle`
    shape: DebugDrawShape,
    /// x (선의 시작, 사각형·원의 가운데)
    x: f64,
    /// y
    y: f64,
    /// 선의 끝 x
    x2: Option<f64>,
    /// 선의 끝 y
    y2: Option<f64>,
    /// 사각형 너비
    w: Option<f64>,
    /// 사각형 높이
    h: Option<f64>,
    /// 원 반지름
    r: Option<f64>,
    /// 색 (선형 RGBA, 기본 노랑)
    color: Option<Color>,
    /// 유지 시간 초 (기본 3)
    duration_secs: Option<f32>,
}

impl Command for DebugDrawCommand {
    const NAME: &'static str = "debug.draw";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let at = DVec2::new(self.x, self.y);
        let shape = match self.shape {
            DebugDrawShape::Line => DebugShape::Line {
                from: at,
                to: DVec2::new(self.x2.unwrap_or(self.x), self.y2.unwrap_or(self.y)),
            },
            DebugDrawShape::Rect => DebugShape::Rect {
                center: at,
                size: DVec2::new(self.w.unwrap_or(32.0), self.h.unwrap_or(32.0)),
            },
            DebugDrawShape::Circle => DebugShape::Circle {
                center: at,
                radius: self.r.unwrap_or(16.0),
            },
        };
        let secs = self.duration_secs.unwrap_or(3.0);
        let draw = ctx.world.resource_mut::<DebugDraw>().ok_or_else(|| {
            CommandError::new(
                codes::INTERNAL,
                "DebugDraw가 없습니다 (GraphicsPlugin 필요)",
            )
        })?;
        draw.shape_for(shape, self.color.unwrap_or(Color::YELLOW), secs);
        Ok(json!({ "shapes": draw.len(), "duration_secs": secs }))
    }
}

/// 스크린숏 요청 리소스. 렌더러가 이번 프레임을 그린 뒤 PNG로 저장하고 지운다.
#[derive(Debug, Clone)]
pub struct ScreenshotRequest {
    /// 저장 경로.
    pub path: PathBuf,
    /// UI(개발 도구 등)까지 찍는다 (헤드리스 오프스크린에서).
    pub ui: bool,
}

/// 이번 프레임 화면을 PNG로 저장한다. 헤드리스는 `--offscreen`일 때만.
#[derive(Reflect, Default)]
pub struct RenderScreenshot {
    /// 저장 경로 (기본 `saved/screenshots/shot-<유닉스ms>.png`)
    path: Option<String>,
    /// 참이면 UI(개발 도구·그래프 뷰)까지 찍는다 (헤드리스 `--offscreen`에서만)
    ui: Option<bool>,
}

impl Command for RenderScreenshot {
    const NAME: &'static str = "render.screenshot";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        if !ctx.world.contains_resource::<RendererAvailable>() {
            return Err(CommandError::new(
                codes::UNSUPPORTED,
                "렌더러가 없어 스크린숏을 찍을 수 없습니다",
            )
            .hint(
                "창 모드로 실행하거나, 헤드리스라면 --offscreen을 주세요 (render 기능이 있는 빌드)",
            ));
        }
        let path = self.path.map_or_else(
            || {
                PathBuf::from(format!(
                    "saved/screenshots/shot-{}.png",
                    engine_platform::clock::unix_millis()
                ))
            },
            PathBuf::from,
        );
        let frame = ctx.frame();
        ctx.world.insert_resource(ScreenshotRequest {
            path: path.clone(),
            ui: self.ui.unwrap_or(false),
        });
        // 렌더 스레드가 켜져 있으면 파일은 다음 프레임에 써진다.
        let pipelined = ctx
            .world
            .resource::<RenderPipeline>()
            .is_some_and(|p| p.enabled);
        ctx.world.insert_resource(CommandBarrier {
            until_frame: frame + u64::from(pipelined),
        });
        Ok(
            json!({ "path": path.display().to_string(), "frame": frame, "render_thread": pipelined }),
        )
    }
}

/// 렌더 스레드 켜고 끄기 리소스. 켜면 화면·스크린숏이 한 프레임 늦다.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RenderPipeline {
    /// 렌더 스레드를 쓰는지.
    pub enabled: bool,
}

/// 렌더 스레드를 켜거나 끈다 (다음 프레임부터). 인자 없이 부르면 지금 상태만 돌려준다.
#[derive(Reflect, Default)]
pub struct RenderPipelineCommand {
    /// 켤지 (없으면 그대로)
    enabled: Option<bool>,
}

impl Command for RenderPipelineCommand {
    const NAME: &'static str = "render.pipeline";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        if !ctx.world.contains_resource::<RendererAvailable>() {
            return Err(CommandError::new(codes::UNSUPPORTED, "렌더러가 없습니다")
                .hint("창 모드로 실행하거나, 헤드리스라면 --offscreen을 주세요"));
        }
        let before = ctx
            .world
            .resource::<RenderPipeline>()
            .is_some_and(|p| p.enabled);
        let enabled = self.enabled.unwrap_or(before);
        ctx.world.insert_resource(RenderPipeline { enabled });
        Ok(json!({
            "before": before,
            "enabled": enabled,
            "applies": "다음 Render 스테이지부터",
            "note": "켜면 화면·스크린숏은 한 프레임 늦고, stats.frame의 rendered_frame이 그린 프레임 번호",
        }))
    }
}

/// 렌더러가 있다는 표시 리소스 (`engine_render`가 넣는다).
#[derive(Debug, Clone, Copy, Default)]
pub struct RendererAvailable;

/// GPU 어댑터 하나의 정보.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GpuAdapter {
    /// 이름
    pub name: String,
    /// 백엔드 (`Vulkan`·`Dx12`·`Metal`·`Gl`)
    pub backend: String,
    /// 종류 (`DiscreteGpu`·`IntegratedGpu`·`VirtualGpu`·`Cpu`·`Other`)
    pub kind: String,
    /// 드라이버 이름과 버전
    pub driver: String,
    /// 엔진이 쓰는 기능·한도를 모두 갖췄는지
    pub full: bool,
    /// CPU로 그리는 소프트웨어 어댑터인지
    pub software: bool,
    /// 텍스처 한 변의 최대 크기
    pub max_texture: u32,
}

impl GpuAdapter {
    /// 명령 결과용 JSON.
    #[must_use]
    pub fn to_json(&self) -> Json {
        json!({
            "name": self.name, "backend": self.backend, "kind": self.kind, "driver": self.driver,
            "full": self.full, "software": self.software, "max_texture": self.max_texture,
        })
    }
}

/// 렌더러가 고른 GPU와 고를 수 있던 GPU들 (`engine_render`가 넣는다, `render.gpu`가 읽는다).
#[derive(Debug, Clone, Default)]
pub struct GpuInfo {
    /// 쓰는 어댑터
    pub adapter: GpuAdapter,
    /// 조건(`--gpu`)에 맞은 어댑터 전부 (시도 순서)
    pub available: Vec<GpuAdapter>,
}

/// GPU 장치를 잃은 상황을 흉내 내라는 요청 (`render.lose_device`가 넣고 렌더러가 처리한다).
#[derive(Debug, Clone, Copy, Default)]
pub struct LoseDeviceRequest;

/// 쓰는 GPU 어댑터(이름·백엔드·드라이버)와 고를 수 있던 어댑터 목록. 다른 것을 쓰려면 `--gpu <백엔드|software|이름 일부>`
#[derive(Reflect, Default)]
pub struct RenderGpu {}

impl Command for RenderGpu {
    const NAME: &'static str = "render.gpu";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let Some(info) = ctx.world.resource::<GpuInfo>() else {
            return Err(CommandError::new(codes::UNSUPPORTED, "렌더러가 없습니다")
                .hint("창 모드로 실행하거나, 헤드리스라면 --offscreen을 주세요 (첫 프레임을 그린 뒤부터 보입니다)"));
        };
        let available: Vec<Json> = info.available.iter().map(GpuAdapter::to_json).collect();
        Ok(json!({ "adapter": info.adapter.to_json(), "available": available }))
    }
}

/// GPU 장치 손실(드라이버 재시작·제거)을 흉내 낸다: 다음 프레임에 오류를 남기고 종료 코드 2로 끝난다 (시험용)
#[derive(Reflect, Default)]
pub struct RenderLoseDevice {}

impl Command for RenderLoseDevice {
    const NAME: &'static str = "render.lose_device";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        if !ctx.world.contains_resource::<RendererAvailable>() {
            return Err(CommandError::new(codes::UNSUPPORTED, "렌더러가 없습니다")
                .hint("창 모드로 실행하거나, 헤드리스라면 --offscreen을 주세요"));
        }
        ctx.world.insert_resource(LoseDeviceRequest);
        Ok(json!({ "applies": "다음 Render 스테이지" }))
    }
}

/// 렌더러가 마지막 프레임에 실행한 패스 그래프 (`engine_render`가 채운다, `render.graph`가 읽는다).
#[derive(Debug, Clone, Default)]
pub struct RenderGraphReport {
    /// 프레임 번호
    pub frame: u64,
    /// 실행 순서대로: (이름, 읽은 자원, 쓴 자원, 그리기 호출 수)
    pub passes: Vec<PassReport>,
    /// 선언됐지만 빠진 패스: (이름, 이유)
    pub culled: Vec<(String, String)>,
    /// 자원: (이름, 설명 — 형식·크기)
    pub resources: Vec<(String, String)>,
    /// 스프라이트 사용자 셰이더 컴파일 결과
    pub materials: Vec<MaterialReport>,
}

/// 스프라이트 셰이더 하나의 컴파일 결과.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MaterialReport {
    /// 셰이더 파일
    pub path: String,
    /// 오류 (없으면 성공, 있으면 내장 머티리얼로 그린다)
    pub error: Option<String>,
}

/// 실행된 패스 하나.
#[derive(Debug, Clone, Default)]
pub struct PassReport {
    /// 이름
    pub name: String,
    /// 읽은 자원
    pub reads: Vec<String>,
    /// 쓴 자원 (처음 쓰는 패스가 지운다)
    pub writes: Vec<String>,
    /// 그리기 호출 수
    pub draws: u32,
    /// GPU 시간 (ns, 몇 프레임 전 측정값. 측정할 수 없으면 `None`)
    pub gpu_ns: Option<u64>,
}

/// 렌더 그래프: 마지막 프레임의 패스 순서, 읽고 쓴 자원, 그리기 수, 패스별 GPU 시간(`gpu_ms`), 빠진 패스와 이유.
#[derive(Reflect, Default)]
pub struct RenderGraph {}

impl Command for RenderGraph {
    const NAME: &'static str = "render.graph";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let Some(report) = ctx.world.resource::<RenderGraphReport>() else {
            return Err(CommandError::new(
                codes::UNSUPPORTED,
                "아직 그린 프레임이 없습니다 (렌더러가 없거나 첫 프레임 전)",
            )
            .hint("창 모드 또는 --offscreen으로 실행하세요"));
        };
        let passes: Vec<Json> = report
            .passes
            .iter()
            .map(|p| {
                #[expect(clippy::cast_precision_loss, reason = "ns → ms 표시용, 한 프레임 시간은 f64로 정확하다")]
                let gpu_ms = p.gpu_ns.map(|ns| ns as f64 / 1e6);
                json!({ "name": p.name, "reads": p.reads, "writes": p.writes, "draws": p.draws, "gpu_ms": gpu_ms })
            })
            .collect();
        let culled: Vec<Json> = report
            .culled
            .iter()
            .map(|(name, why)| json!({ "name": name, "reason": why }))
            .collect();
        let resources: Vec<Json> = report
            .resources
            .iter()
            .map(|(name, desc)| json!({ "name": name, "desc": desc }))
            .collect();
        Ok(
            json!({ "rendered_frame": report.frame, "passes": passes, "culled": culled, "resources": resources }),
        )
    }
}

/// 정렬 레이어 목록을 보거나, `name`을 주면 레이어를 넣고 바꾼다 (`before` 앞에, 없으면 맨 뒤).
#[derive(Reflect, Default)]
pub struct RenderLayers {
    /// 넣거나 바꿀 레이어 이름
    name: Option<String>,
    /// 이 레이어 안에서 y 정렬 (기본 false)
    y_sort: Option<bool>,
    /// 이 레이어 앞에 넣는다
    before: Option<String>,
}

impl Command for RenderLayers {
    const NAME: &'static str = "render.layers";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let layers = ctx
            .world
            .resource_mut::<SortingLayers>()
            .ok_or_else(|| CommandError::new(codes::INTERNAL, "SortingLayers가 없습니다"))?;
        if let Some(name) = &self.name {
            let keep_place = self.before.is_none() && layers.find(name).is_some();
            if keep_place {
                if let Some(l) = layers.layers.iter_mut().find(|l| &l.name == name) {
                    l.y_sort = self.y_sort.unwrap_or(l.y_sort);
                }
            } else {
                *layers = std::mem::take(layers).with(
                    name,
                    self.y_sort.unwrap_or(false),
                    self.before.as_deref(),
                );
            }
        }
        let list: Vec<Json> = layers
            .layers
            .iter()
            .map(|l| json!({ "name": l.name, "y_sort": l.y_sort }))
            .collect();
        Ok(json!({ "layers": list }))
    }
}

/// 렌더 보간 상태: 지난 틱·이번 틱 위치, 화면에 그린 위치, 보간 계수 (`Interpolate`가 붙은 루트 엔티티).
#[derive(Reflect, Default)]
pub struct RenderInterpolation {
    /// 이름·씬 키·ID
    entity: String,
}

impl Command for RenderInterpolation {
    const NAME: &'static str = "render.interpolation";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        use engine_transform::{GlobalTransform, Interpolate, Transform};
        let entity = ctx.resolve_entity(&self.entity)?;
        let world = &*ctx.world;
        let interpolate = world
            .get::<Interpolate>(entity)
            .ok_or_else(|| CommandError::component_missing(&self.entity, "Interpolate"))?;
        let xy = |v: glam::DVec3| [v.x, v.y];
        Ok(json!({
            "alpha": world.resource::<engine_time::Time>().map(engine_time::Time::fixed_overstep),
            "previous": interpolate.previous.map(|t| xy(t.translation)),
            "current": world.get::<Transform>(entity).map(|t| xy(t.translation)),
            "drawn": world.get::<GlobalTransform>(entity).map(|g| xy(g.translation)),
            "applied": interpolate.applied,
        }))
    }
}

/// 사용자 셰이더(`SpriteMaterial`·`SurfaceShader3d`)의 컴파일 결과: 파일·성공·오류 (저장하면 다시 컴파일된다).
#[derive(Reflect, Default)]
pub struct RenderMaterials {}

impl Command for RenderMaterials {
    const NAME: &'static str = "render.materials";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        if !ctx.world.contains_resource::<RendererAvailable>() {
            return Err(CommandError::new(codes::UNSUPPORTED, "렌더러가 없습니다")
                .hint("--headless --offscreen으로 실행하면 GPU로 그립니다"));
        }
        let list: Vec<Json> =
            ctx.world
                .resource::<RenderGraphReport>()
                .map_or_else(Vec::new, |r| {
                    r.materials
                    .iter()
                    .map(|m| json!({ "path": m.path, "ok": m.error.is_none(), "error": m.error }))
                    .collect()
                });
        Ok(json!({ "materials": list }))
    }
}

/// 반사 프로브와 라이트 프로브 격자를 다시 굽는다 (`entity`를 빼면 모두). 결과는 `render.graph` 자원 `probes`의 구운 수, `probe_grid`의 바퀴 수.
#[derive(Reflect, Default)]
pub struct RenderProbeBake {
    /// 프로브 엔티티 (이름, 씬 키, 또는 ID)
    pub entity: Option<String>,
}

impl Command for RenderProbeBake {
    const NAME: &'static str = "render.probe_bake";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let only = self
            .entity
            .as_deref()
            .map(|e| ctx.resolve_entity(e))
            .transpose()?;
        let mut baked = Vec::new();
        for (entity, probe) in ctx
            .world
            .query::<(engine_ecs::Entity, &mut crate::ReflectionProbe3d)>()
        {
            if only.is_none_or(|o| o == entity) {
                probe.revision = probe.revision.wrapping_add(1);
                baked.push(entity.to_string());
            }
        }
        let mut grids = Vec::new();
        for (entity, grid) in ctx
            .world
            .query::<(engine_ecs::Entity, &mut crate::LightProbeGrid3d)>()
        {
            if only.is_none_or(|o| o == entity) {
                grid.revision = grid.revision.wrapping_add(1);
                grids.push(entity.to_string());
            }
        }
        Ok(json!({ "probes": baked, "grids": grids }))
    }
}
