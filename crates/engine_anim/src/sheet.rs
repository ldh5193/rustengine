//! 스프라이트 시트 에셋 `*.sheet.ron`: 이미지, 프레임 영역, 클립.

use engine_asset::AssetRef;
use engine_graphics::ImageRect;
use engine_reflect::{Reflect, Value, ron};
use glam::Vec2;

/// 격자 자르기. `columns`·`rows`가 0이면 격자 없음.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct SheetGrid {
    /// 칸 크기 (픽셀)
    pub cell: Vec2,
    /// 열 수
    pub columns: u32,
    /// 행 수
    pub rows: u32,
    /// 이미지 가장자리 여백 (픽셀)
    pub margin: Vec2,
    /// 칸 사이 간격 (픽셀)
    pub spacing: Vec2,
}

/// 클립 재생 방식.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlayMode {
    /// 끝나면 처음부터
    #[default]
    Loop,
    /// 한 번 재생하고 마지막 프레임에서 멈춤
    Once,
    /// 끝까지 갔다가 거꾸로 돌아옴
    PingPong,
}

/// 클립의 특정 프레임에서 나가는 이벤트.
#[derive(Reflect, Debug, Clone, PartialEq, Default)]
pub struct ClipEvent {
    /// 클립 안 프레임 순서 (0부터)
    pub frame: u32,
    /// 이벤트 이름
    pub name: String,
}

/// 애니메이션 클립.
#[derive(Reflect, Debug, Clone, PartialEq)]
pub struct SheetClip {
    /// 이름
    pub name: String,
    /// 시트 프레임 번호 목록 (격자는 왼쪽 위부터 행 우선, 그 뒤 `rects`)
    pub frames: Vec<u32>,
    /// 초당 프레임
    pub fps: f32,
    /// 프레임별 길이 (초). 비우면 `1 / fps`
    pub durations: Vec<f32>,
    /// 재생 방식
    pub mode: PlayMode,
    /// 프레임 이벤트
    pub events: Vec<ClipEvent>,
}

impl Default for SheetClip {
    fn default() -> Self {
        Self {
            name: String::new(),
            frames: Vec::new(),
            fps: 10.0,
            durations: Vec::new(),
            mode: PlayMode::Loop,
            events: Vec::new(),
        }
    }
}

impl SheetClip {
    /// 재생 순서의 길이 (핑퐁은 되돌아오는 프레임 포함).
    #[must_use]
    pub fn steps(&self) -> usize {
        let n = self.frames.len();
        if self.mode == PlayMode::PingPong && n > 2 {
            2 * n - 2
        } else {
            n
        }
    }

    /// 재생 순서 `step`의 클립 안 프레임 순서.
    #[must_use]
    pub fn frame_at(&self, step: usize) -> usize {
        let n = self.frames.len();
        if step < n { step } else { 2 * n - 2 - step }
    }

    /// 클립 안 프레임 `index`의 길이 (초).
    #[must_use]
    pub fn duration(&self, index: usize) -> f32 {
        self.durations
            .get(index)
            .copied()
            .unwrap_or(1.0 / self.fps)
            .max(1e-4)
    }
}

/// 스프라이트 시트.
#[derive(Reflect, Debug, Clone, PartialEq, Default)]
pub struct SpriteSheet {
    /// 이미지
    pub image: AssetRef,
    /// 격자 자르기
    pub grid: SheetGrid,
    /// 격자 뒤에 붙는 직접 지정 영역
    pub rects: Vec<ImageRect>,
    /// 클립
    pub clips: Vec<SheetClip>,
    #[reflect(skip)]
    cached: Vec<ImageRect>,
}

impl SpriteSheet {
    /// `*.sheet.ron` 텍스트를 읽고 검사한다. 빠진 필드는 기본값.
    ///
    /// # Errors
    /// 문법·타입 오류, 또는 [`SpriteSheet::check`]의 문제.
    pub fn parse(text: &str) -> Result<Self, String> {
        let given = ron::from_str(text).map_err(|e| e.to_string())?;
        let mut value = merge(Self::default().to_value(), given);
        if let Value::Struct(fields) = &mut value
            && let Some((_, Value::List(clips))) = fields.iter_mut().find(|(k, _)| k == "clips")
        {
            let defaults = SheetClip::default().to_value();
            for clip in clips.iter_mut() {
                let given = std::mem::replace(clip, Value::Unit);
                *clip = merge(defaults.clone(), given);
            }
        }
        let mut sheet = Self::from_value(&value).map_err(|e| e.to_string())?;
        let problems = sheet.check();
        if problems.is_empty() {
            sheet.cached = sheet.compute_frames();
            Ok(sheet)
        } else {
            Err(problems.join("; "))
        }
    }

    /// 프레임 영역 목록 (격자, 그 뒤 `rects`). 코드로 만든 시트는 [`SpriteSheet::rebuild`] 뒤에 채워진다.
    #[must_use]
    pub fn frames(&self) -> &[ImageRect] {
        &self.cached
    }

    /// 격자·`rects`를 바꾼 뒤 프레임 목록을 다시 만든다.
    pub fn rebuild(&mut self) {
        self.cached = self.compute_frames();
    }

    fn compute_frames(&self) -> Vec<ImageRect> {
        let g = &self.grid;
        let mut out = Vec::new();
        for row in 0..g.rows {
            for column in 0..g.columns {
                #[expect(clippy::cast_precision_loss, reason = "격자 칸 수는 작다")]
                let (c, r) = (column as f32, row as f32);
                out.push(ImageRect::new(
                    g.margin.x + c * (g.cell.x + g.spacing.x),
                    g.margin.y + r * (g.cell.y + g.spacing.y),
                    g.cell.x,
                    g.cell.y,
                ));
            }
        }
        out.extend(self.rects.iter().copied());
        out
    }

    /// 이름으로 클립을 찾는다.
    #[must_use]
    pub fn clip(&self, name: &str) -> Option<&SheetClip> {
        self.clips.iter().find(|c| c.name == name)
    }

    /// 문제 목록 (비었으면 정상).
    #[must_use]
    pub fn check(&self) -> Vec<String> {
        let mut problems = Vec::new();
        if self.image.path.is_empty() && self.image.uid.is_none() {
            problems.push("image가 없습니다".to_owned());
        }
        let g = &self.grid;
        if (g.columns > 0 || g.rows > 0) && (g.cell.x <= 0.0 || g.cell.y <= 0.0) {
            problems.push("grid.cell 크기가 0입니다".to_owned());
        }
        let total = self.compute_frames().len();
        for (i, clip) in self.clips.iter().enumerate() {
            let name = &clip.name;
            if name.is_empty() {
                problems.push(format!("clips[{i}]: name이 없습니다"));
            } else if self.clips[..i].iter().any(|c| &c.name == name) {
                problems.push(format!("클립 `{name}`이 두 번 있습니다"));
            }
            if clip.frames.is_empty() {
                problems.push(format!("클립 `{name}`: frames가 비었습니다"));
            }
            if let Some(bad) = clip.frames.iter().find(|&&f| f as usize >= total) {
                problems.push(format!(
                    "클립 `{name}`: 프레임 {bad}이 없습니다 (시트 프레임 {total}개)"
                ));
            }
            if clip.fps <= 0.0 && clip.durations.is_empty() {
                problems.push(format!("클립 `{name}`: fps가 0 이하입니다"));
            }
            if !clip.durations.is_empty() && clip.durations.len() != clip.frames.len() {
                problems.push(format!(
                    "클립 `{name}`: durations {}개 ≠ frames {}개",
                    clip.durations.len(),
                    clip.frames.len()
                ));
            }
            for event in &clip.events {
                if event.frame as usize >= clip.frames.len() {
                    problems.push(format!(
                        "클립 `{name}`: 이벤트 `{}`의 frame {}이 클립 밖입니다",
                        event.name, event.frame
                    ));
                }
            }
        }
        problems
    }
}

fn merge(defaults: Value, given: Value) -> Value {
    let given = match (&defaults, given) {
        (Value::Struct(_), Value::Enum { data, .. }) if matches!(*data, Value::Struct(_)) => *data,
        (_, other) => other,
    };
    match (defaults, given) {
        (Value::Struct(mut base), Value::Struct(fields)) => {
            for (key, value) in fields {
                if let Some(slot) = base.iter_mut().find(|(k, _)| *k == key) {
                    let old = std::mem::replace(&mut slot.1, Value::Unit);
                    slot.1 = merge(old, value);
                } else {
                    base.push((key, value));
                }
            }
            Value::Struct(base)
        }
        (_, given) => given,
    }
}
