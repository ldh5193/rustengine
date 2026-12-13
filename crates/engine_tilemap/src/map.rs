//! 타일맵 데이터: 범례, 층, `Tilemap` 컴포넌트와 칸 읽기·쓰기.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};

use engine_asset::AssetRef;
use engine_ecs::Component;
use engine_graphics::Color;
use engine_reflect::Reflect;
use glam::{DVec2, Vec2};

use crate::chunks::{LayerState, MapState, TileFrames, cell_frame};
use crate::grid;
use crate::{CHUNK, EMPTY, Grid, TilemapCache, is_blank};

/// 타일을 바꾸지 못한 까닭.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum TilemapError {
    /// 범례에 없는 글자.
    #[error("범례에 없는 글자 `{0}`")]
    UnknownSymbol(char),
    /// 범례가 타일 번호 범위를 넘는다.
    #[error("범례가 너무 큽니다")]
    LegendTooLarge,
    /// 없는 층 번호.
    #[error("층 {0}이 없습니다")]
    NoLayer(usize),
}

/// 범례 한 줄: 글자 → 타일셋 프레임 (하나, 애니메이션, 또는 자동 타일).
#[derive(Reflect, Debug, Clone, PartialEq)]
#[reflect(default)]
pub struct TileLegend {
    /// 글자 한 개 (`.`·공백은 빈 칸)
    pub symbol: String,
    /// 타일셋 시트의 프레임 번호
    pub frame: u32,
    /// 애니메이션 프레임 (둘 이상이면 `fps`로 돈다)
    pub frames: Vec<u32>,
    /// 애니메이션 초당 프레임
    pub fps: f32,
    /// 자동 타일 프레임 16개: 같은 글자 이웃(위 1, 오른쪽 2, 아래 4, 왼쪽 8)의 합이 번호
    pub auto: Vec<u32>,
    /// 충돌 층에서의 모양 (가득·경사·반 칸·없음)
    pub shape: TileShape,
}

/// 충돌 층의 칸 모양. 가득 찬 칸끼리는 큰 사각형으로 합치고, 나머지는 칸마다 다각형.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TileShape {
    /// 칸 전체
    #[default]
    Full,
    /// 왼쪽 아래 → 오른쪽 위 경사 (`/`)
    SlopeUp,
    /// 왼쪽 위 → 오른쪽 아래 경사 (`\`)
    SlopeDown,
    /// 아래 절반
    HalfBottom,
    /// 충돌 없음 (장식)
    None,
}

impl TileShape {
    /// 칸 가운데 기준 꼭짓점 (칸 크기 `w`×`h`, y 위로).
    #[must_use]
    pub fn points(self, w: f64, h: f64) -> Vec<glam::DVec2> {
        use glam::DVec2;
        let (x, y) = (w * 0.5, h * 0.5);
        match self {
            Self::Full => vec![
                DVec2::new(-x, -y),
                DVec2::new(x, -y),
                DVec2::new(x, y),
                DVec2::new(-x, y),
            ],
            Self::SlopeUp => vec![DVec2::new(-x, -y), DVec2::new(x, -y), DVec2::new(x, y)],
            Self::SlopeDown => vec![DVec2::new(-x, -y), DVec2::new(x, -y), DVec2::new(-x, y)],
            Self::HalfBottom => vec![
                DVec2::new(-x, -y),
                DVec2::new(x, -y),
                DVec2::new(x, 0.0),
                DVec2::new(-x, 0.0),
            ],
            Self::None => Vec::new(),
        }
    }
}

impl Default for TileLegend {
    fn default() -> Self {
        Self {
            symbol: String::new(),
            frame: 0,
            frames: Vec::new(),
            fps: 4.0,
            auto: Vec::new(),
            shape: TileShape::Full,
        }
    }
}

/// 타일 층.
#[derive(Reflect, Debug, Clone, PartialEq)]
#[reflect(default)]
pub struct TileLayer {
    /// 이름
    pub name: String,
    /// 앞뒤 (엔티티 z에 더함)
    pub z: f32,
    /// 곱할 색
    pub color: Color,
    /// 채워진 칸이 정적 콜라이더가 된다
    pub collision: bool,
    /// 충돌 칸이 한쪽 방향 발판 (위에서 내려오는 것만 막음)
    pub one_way: bool,
    /// 충돌 칸(사각형으로 합친 것)이 2D 빛을 가린다 (`LightOccluder2d`, 그림자 켠 빛)
    pub occluders: bool,
    /// 위에서 아래로 한 줄씩. 범례 글자, `.`·공백 = 빈 칸
    pub rows: Vec<String>,
    /// 정렬 레이어 이름 (`SortingLayers`, 비면 "default")
    pub sort_layer: String,
    /// 정렬 레이어 안 순서
    pub order: i32,
}

impl Default for TileLayer {
    fn default() -> Self {
        Self {
            name: String::new(),
            z: 0.0,
            color: Color::WHITE,
            collision: false,
            one_way: false,
            occluders: false,
            rows: Vec::new(),
            sort_layer: String::new(),
            order: 0,
        }
    }
}

/// 타일맵. 엔티티 위치 = 왼쪽 위 모서리, 칸 (x, y)는 오른쪽·아래로 센다.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct Tilemap {
    /// 타일셋 (`*.sheet.ron`의 프레임)
    pub tileset: AssetRef,
    /// 칸 크기 (월드 단위)
    pub tile_size: Vec2,
    /// 글자 → 프레임
    pub legend: Vec<TileLegend>,
    /// 층 (앞의 것부터 그림)
    pub layers: Vec<TileLayer>,
    /// 풀어 놓은 격자·청크 (저장하지 않음, `..Default::default()`로 채운다)
    #[reflect(skip)]
    pub cache: TilemapCache,
}

impl Default for Tilemap {
    fn default() -> Self {
        Self {
            tileset: AssetRef::default(),
            tile_size: Vec2::splat(16.0),
            legend: Vec::new(),
            layers: Vec::new(),
            cache: TilemapCache::default(),
        }
    }
}

/// 타일맵이 만든 충돌 엔티티 표시 (저장하지 않는다).
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct TileCollider;

pub(crate) static REVISION: AtomicU64 = AtomicU64::new(1);

impl Tilemap {
    /// 층 번호 (이름 또는 숫자, 빈 문자열 = 0).
    #[must_use]
    pub fn layer_index(&self, layer: &str) -> Option<usize> {
        if layer.is_empty() {
            return (!self.layers.is_empty()).then_some(0);
        }
        self.layers
            .iter()
            .position(|l| l.name == layer)
            .or_else(|| layer.parse().ok().filter(|i| *i < self.layers.len()))
    }

    /// 칸 글자 (`.` = 빈 칸).
    #[must_use]
    pub fn tile(&self, layer: usize, x: usize, y: usize) -> char {
        self.layers
            .get(layer)
            .map_or('.', |l| grid::symbol_at(&l.rows, x, y))
    }

    /// 칸을 바꾼다. 맵 밖이면 늘린다.
    ///
    /// # Errors
    /// 층이 없거나 범례에 없는 글자.
    pub fn set_tile(
        &mut self,
        layer: usize,
        x: usize,
        y: usize,
        symbol: char,
    ) -> Result<(), TilemapError> {
        self.fill(layer, x, y, 1, 1, symbol)
    }

    /// 사각형을 한 글자로 채운다.
    ///
    /// # Errors
    /// 층이 없거나 범례에 없는 글자.
    pub fn fill(
        &mut self,
        layer: usize,
        x: usize,
        y: usize,
        w: usize,
        h: usize,
        symbol: char,
    ) -> Result<(), TilemapError> {
        let tile = if is_blank(symbol) {
            EMPTY
        } else {
            let index = self
                .legend
                .iter()
                .position(|l| l.symbol.chars().eq([symbol]))
                .ok_or(TilemapError::UnknownSymbol(symbol))?;
            u16::try_from(index).map_err(|_| TilemapError::LegendTooLarge)?
        };
        let rows = &mut self
            .layers
            .get_mut(layer)
            .ok_or(TilemapError::NoLayer(layer))?
            .rows;
        for yy in y..y + h {
            for xx in x..x + w {
                grid::set_symbol(rows, xx, yy, if is_blank(symbol) { '.' } else { symbol });
            }
        }
        if let Some(state) = &mut self.cache.0 {
            state.revision = REVISION.fetch_add(1, Ordering::Relaxed);
        }
        if let Some(state) = &mut self.cache.0
            && let Some(l) = state.layers.get_mut(layer)
        {
            for yy in y..y + h {
                for xx in x..x + w {
                    l.grid.set(xx, yy, tile);
                }
            }
            for yy in y.saturating_sub(1)..=y + h {
                for xx in x.saturating_sub(1)..=x + w {
                    l.dirty.insert((xx / CHUNK, yy / CHUNK));
                }
            }
        }
        Ok(())
    }

    /// `(x, y)`와 같은 글자로 이어진(위·아래·왼쪽·오른쪽) 칸들 (채우기 붓, 맵 안, 4096칸까지).
    #[must_use]
    pub fn flood_cells(&self, layer: usize, x: usize, y: usize) -> Vec<(usize, usize)> {
        let (width, height) = self.size();
        if x >= width || y >= height {
            return Vec::new();
        }
        let target = self.tile(layer, x, y);
        let mut seen = std::collections::HashSet::new();
        let mut stack = vec![(x, y)];
        let mut out = Vec::new();
        while let Some((cx, cy)) = stack.pop() {
            if out.len() >= 4096 || !seen.insert((cx, cy)) || self.tile(layer, cx, cy) != target {
                continue;
            }
            out.push((cx, cy));
            if cx > 0 {
                stack.push((cx - 1, cy));
            }
            if cy > 0 {
                stack.push((cx, cy - 1));
            }
            if cx + 1 < width {
                stack.push((cx + 1, cy));
            }
            if cy + 1 < height {
                stack.push((cx, cy + 1));
            }
        }
        out.sort_unstable_by_key(|&(cx, cy)| (cy, cx));
        out
    }

    /// 충돌 층에 채워진 칸인지.
    #[must_use]
    pub fn solid(&self, x: usize, y: usize) -> bool {
        match &self.cache.0 {
            Some(state) => self
                .layers
                .iter()
                .zip(&state.layers)
                .any(|(l, s)| l.collision && s.grid.get(x, y) != EMPTY),
            None => self
                .layers
                .iter()
                .any(|l| l.collision && !is_blank(grid::symbol_at(&l.rows, x, y))),
        }
    }

    /// 격자 크기 (칸, 가장 넓은·높은 층 기준).
    #[must_use]
    pub fn size(&self) -> (usize, usize) {
        let width = self
            .layers
            .iter()
            .flat_map(|l| l.rows.iter().map(|r| r.chars().count()))
            .max()
            .unwrap_or(0);
        let height = self.layers.iter().map(|l| l.rows.len()).max().unwrap_or(0);
        (width, height)
    }

    /// 칸이 바뀔 때마다 바뀌는 번호 (아직 풀지 않았으면 0).
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.cache.0.as_ref().map_or(0, |s| s.revision)
    }

    /// 줄 글자를 코드에서 직접 바꾼 뒤 부른다: 다음 프레임에 전부 다시 푼다.
    pub fn mark_changed(&mut self) {
        self.cache.0 = None;
    }

    /// 마지막으로 풀 때의 오류 (범례에 없는 글자 등).
    #[must_use]
    pub fn errors(&self) -> &[String] {
        self.cache.0.as_ref().map_or(&[], |s| &s.errors)
    }

    /// 칸 (x, y)의 가운데 (맵 기준, 스케일 전).
    #[must_use]
    pub fn cell_center(&self, x: usize, y: usize) -> DVec2 {
        #[expect(
            clippy::cast_precision_loss,
            reason = "칸 좌표는 f32·f64가 정확히 담는 작은 정수"
        )]
        let (x, y) = (x as f64, y as f64);
        DVec2::new(
            (x + 0.5) * f64::from(self.tile_size.x),
            -(y + 0.5) * f64::from(self.tile_size.y),
        )
    }

    /// 맵 기준 점의 칸 (맵 왼쪽·위 밖이면 `None`).
    #[must_use]
    pub fn cell_at(&self, local: DVec2) -> Option<(usize, usize)> {
        let x = local.x / f64::from(self.tile_size.x);
        let y = -local.y / f64::from(self.tile_size.y);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "0 이상만 칸으로 바꾼다"
        )]
        (x >= 0.0 && y >= 0.0).then_some((x as usize, y as usize))
    }

    /// 칸이 지금 그리는 시트 프레임 (자동 타일·애니메이션 반영, 처음 그리기 전이나 빈 칸이면 `None`).
    #[must_use]
    pub fn frame_at(&self, layer: usize, x: usize, y: usize) -> Option<u32> {
        let state = self.cache.0.as_deref()?;
        let grid = &state.layers.get(layer)?.grid;
        let cell = grid.get(x, y);
        if cell == EMPTY {
            return None;
        }
        cell_frame(&state.tiles, &state.ticks, grid, (x, y), cell).map(|(f, _)| f)
    }

    pub(crate) fn decode(&self) -> MapState {
        let mut symbols = HashMap::new();
        let mut errors = Vec::new();
        for (i, entry) in self.legend.iter().enumerate() {
            let mut chars = entry.symbol.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) if !is_blank(c) => {
                    symbols.insert(c, u16::try_from(i).unwrap_or(EMPTY - 1));
                    if !entry.auto.is_empty() && entry.auto.len() != 16 {
                        errors.push(format!(
                            "legend[{i}] `{c}`: auto는 프레임 16개여야 합니다 ({}개)",
                            entry.auto.len()
                        ));
                    }
                }
                _ => errors.push(format!(
                    "legend[{i}]: 글자 하나여야 합니다 (`{}`)",
                    entry.symbol
                )),
            }
        }
        let layers = self
            .layers
            .iter()
            .map(|layer| {
                let (grid, problems) = Grid::decode(&layer.rows, &symbols);
                errors.extend(
                    problems
                        .into_iter()
                        .map(|p| format!("층 `{}` {p}", layer.name)),
                );
                let (cw, ch) = grid.chunks();
                LayerState {
                    grid,
                    chunks: HashMap::new(),
                    dirty: (0..ch)
                        .flat_map(|cy| (0..cw).map(move |cx| (cx, cy)))
                        .collect(),
                    retint: HashSet::new(),
                    published: None,
                }
            })
            .collect();
        MapState {
            revision: REVISION.fetch_add(1, Ordering::Relaxed),
            tiles: self.legend.iter().map(TileFrames::of).collect(),
            ticks: vec![0; self.legend.len()],
            shapes: self.legend.iter().map(|l| l.shape).collect(),
            sheet_generation: u64::MAX,
            layers,
            errors,
        }
    }
}
