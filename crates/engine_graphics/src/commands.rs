//! 그리기 관련 명령: 디버그 도형, 스크린숏.

use std::path::PathBuf;

use engine_command::{
    Access, Command, CommandBarrier, CommandContext, CommandError, Json, codes, json,
};
use engine_reflect::Reflect;
use glam::DVec2;

use crate::{Color, DebugDraw, DebugShape};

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

/// 월드 좌표에 디버그 도형을 그린다 (선·사각형·원). 사람과 AI가 같은 화면을 보며 위치를 짚을 때 쓴다.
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

/// 이번 프레임 화면을 PNG로 저장한다. 다음 명령은 파일이 써진 뒤 실행된다. 헤드리스는 `--offscreen`일 때만.
#[derive(Reflect, Default)]
pub struct RenderScreenshot {
    /// 저장 경로 (기본 `saved/screenshots/shot-<유닉스ms>.png`)
    path: Option<String>,
    /// 참이면 UI(개발 도구·그래프 뷰)까지 찍는다. 헤드리스 `--offscreen`에서만 (창 모드 UI는 화면에만 그려짐)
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
        // 렌더 스레드가 켜져 있으면 파일은 다음 프레임의 동기화 때 써진다 → 한 프레임 더 기다린다.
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

/// 렌더 스레드(M13) 켜고 끄기 리소스. 바꾸면 다음 Render 스테이지부터 적용된다 (`--render-thread`, `render.pipeline`).
///
/// 켜면 게임이 N+1 프레임을 계산하는 동안 렌더 스레드가 N 프레임을 그린다. 화면·스크린숏은 한 프레임 늦고,
/// 렌더 결과(`render.graph`, `stats.frame`)에는 그린 프레임 번호가 붙는다.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RenderPipeline {
    /// 렌더 스레드를 쓰는지.
    pub enabled: bool,
}

/// 렌더 스레드를 켜거나 끈다 (UE `-norenderthread`를 실행 중에). 다음 프레임부터 적용, GPU 다시 초기화 없음.
///
/// 켜면 게임 로직과 렌더가 겹쳐 돌아 프레임 시간이 (합 → 큰 쪽)으로 준다. 화면은 한 프레임 늦는다.
/// 인자 없이 부르면 지금 상태만 돌려준다.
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
}

/// 렌더 그래프: 마지막 프레임의 패스 실행 순서, 각 패스가 읽고 쓴 자원, 그리기 수, 빠진 패스와 이유 (UE `r.RDG.Debug`).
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
            .map(|p| json!({ "name": p.name, "reads": p.reads, "writes": p.writes, "draws": p.draws }))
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
