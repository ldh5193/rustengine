//! Extract: 게임 월드 → 렌더 데이터. 위치는 f64로 카메라를 뺀 뒤 f32로 줄인다 (2D는 `two::extract`, 3D는 `three::extract`).

use engine_graphics::Color;

use crate::shader_source::ShaderData;
use crate::three::extract::Frame3d;
use crate::two::extract::{BatchData, FxData, Light2dData, SpriteData};

/// 한 프레임의 렌더 데이터. 프레임마다 내용만 바꾸고 할당은 재사용한다.
#[derive(Debug, Default)]
pub(crate) struct ExtractedFrame {
    pub three: Frame3d,
    pub zoom: f32,
    pub clear: Color,
    pub sprites: Vec<SpriteData>,
    /// z 순서로 정렬된 스프라이트 묶음.
    pub batches: Vec<BatchData>,
    /// (시작, 끝, 색) — 카메라 기준.
    pub lines: Vec<([f32; 2], [f32; 2], [f32; 4])>,
    /// 2D 조명 환경광 (`Lighting2d`가 없으면 `None` = 조명 끔).
    pub ambient2d: Option<[f32; 4]>,
    pub lights2d: Vec<Light2dData>,
    pub fx: Vec<FxData>,
    /// 이번 프레임에 쓰는 사용자 셰이더.
    pub shaders: Vec<ShaderData>,
    /// 화면 페이드 (색, 알파). 알파 0이면 `None`.
    pub fade: Option<[f32; 4]>,
    /// 빛 가림막 네 모서리 (카메라 기준, 둘레 순서).
    /// 가림막 꼭짓점 (카메라 기준), 가림막마다 `occluders`의 (시작, 수)
    pub occluder_points: Vec<[f32; 2]>,
    pub occluders: Vec<(u32, u32)>,
    /// 노멀맵 스프라이트: (스프라이트 번호, 노멀맵 이미지 번호).
    pub normal_sprites: Vec<(usize, u64)>,
    /// 블룸 (세기, 문턱).
    pub bloom: Option<(f32, f32)>,
}
