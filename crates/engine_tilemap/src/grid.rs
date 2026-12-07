//! 글자 격자 ↔ 타일 번호, 청크, 충돌 사각형 합치기.

use std::collections::HashMap;

/// 빈 칸.
pub const EMPTY: u16 = u16::MAX;
/// 청크 한 변의 칸 수.
pub const CHUNK: usize = 32;

/// 빈 칸 글자인지 (`.`·공백).
#[must_use]
pub fn is_blank(symbol: char) -> bool {
    symbol == '.' || symbol == ' '
}

/// 층 하나의 풀어 놓은 격자.
#[derive(Debug, Clone, Default)]
pub struct Grid {
    /// 너비 (칸)
    pub width: usize,
    /// 높이 (칸)
    pub height: usize,
    /// 행 우선 칸 (범례 번호, [`EMPTY`] = 빈 칸)
    pub cells: Vec<u16>,
}

impl Grid {
    /// 줄 글자들을 범례로 푼다. 모르는 글자는 오류 목록에 넣고 빈 칸으로.
    #[must_use]
    pub fn decode(rows: &[String], symbols: &HashMap<char, u16>) -> (Self, Vec<String>) {
        let width = rows.iter().map(|r| r.chars().count()).max().unwrap_or(0);
        let height = rows.len();
        let mut cells = vec![EMPTY; width * height];
        let mut errors = Vec::new();
        for (y, row) in rows.iter().enumerate() {
            for (x, symbol) in row.chars().enumerate() {
                if is_blank(symbol) {
                    continue;
                }
                match symbols.get(&symbol) {
                    Some(&tile) => cells[y * width + x] = tile,
                    None => errors.push(format!("({x}, {y}): 범례에 없는 글자 `{symbol}`")),
                }
            }
        }
        (
            Self {
                width,
                height,
                cells,
            },
            errors,
        )
    }

    /// 칸 값 (밖이면 빈 칸).
    #[must_use]
    pub fn get(&self, x: usize, y: usize) -> u16 {
        if x < self.width && y < self.height {
            self.cells[y * self.width + x]
        } else {
            EMPTY
        }
    }

    /// 칸을 바꾼다. 밖이면 격자를 늘린다.
    pub fn set(&mut self, x: usize, y: usize, tile: u16) {
        if x >= self.width || y >= self.height {
            self.resize((x + 1).max(self.width), (y + 1).max(self.height));
        }
        self.cells[y * self.width + x] = tile;
    }

    fn resize(&mut self, width: usize, height: usize) {
        let mut cells = vec![EMPTY; width * height];
        for y in 0..self.height {
            let from = y * self.width;
            cells[y * width..y * width + self.width]
                .copy_from_slice(&self.cells[from..from + self.width]);
        }
        (self.width, self.height, self.cells) = (width, height, cells);
    }

    /// 청크 (cx, cy) 수.
    #[must_use]
    pub fn chunks(&self) -> (usize, usize) {
        (self.width.div_ceil(CHUNK), self.height.div_ceil(CHUNK))
    }

    /// 청크 안 채워진 칸을 겹치지 않는 사각형 `(x, y, w, h)`로 합친다 (가로로 늘린 뒤 같은 폭 줄을 아래로).
    #[must_use]
    pub fn solid_rects(
        &self,
        cx: usize,
        cy: usize,
        full: &dyn Fn(u16) -> bool,
    ) -> Vec<(usize, usize, usize, usize)> {
        let (x0, y0) = (cx * CHUNK, cy * CHUNK);
        let (x1, y1) = ((x0 + CHUNK).min(self.width), (y0 + CHUNK).min(self.height));
        let mut used = [[false; CHUNK]; CHUNK];
        let solid = |used: &[[bool; CHUNK]; CHUNK], x: usize, y: usize| {
            let cell = self.get(x, y);
            cell != EMPTY && full(cell) && !used[y - y0][x - x0]
        };
        let mut rects = Vec::new();
        for y in y0..y1 {
            for x in x0..x1 {
                if !solid(&used, x, y) {
                    continue;
                }
                let mut w = 1;
                while x + w < x1 && solid(&used, x + w, y) {
                    w += 1;
                }
                let mut h = 1;
                while y + h < y1 && (x..x + w).all(|xx| solid(&used, xx, y + h)) {
                    h += 1;
                }
                for row in &mut used[y - y0..y - y0 + h] {
                    row[x - x0..x - x0 + w].fill(true);
                }
                rects.push((x, y, w, h));
            }
        }
        rects
    }

    /// 청크 안에서 `pick`이 모양을 주는 칸 (가득 찬 칸이 아닌 경사·반 칸).
    pub fn shaped<T>(
        &self,
        cx: usize,
        cy: usize,
        pick: &dyn Fn(u16) -> Option<T>,
    ) -> Vec<(usize, usize, T)> {
        let (x0, y0) = (cx * CHUNK, cy * CHUNK);
        let (x1, y1) = ((x0 + CHUNK).min(self.width), (y0 + CHUNK).min(self.height));
        let mut out = Vec::new();
        for y in y0..y1 {
            for x in x0..x1 {
                let cell = self.get(x, y);
                if cell != EMPTY
                    && let Some(shape) = pick(cell)
                {
                    out.push((x, y, shape));
                }
            }
        }
        out
    }
}

/// 줄 글자 하나를 바꾼다 (짧으면 `.`로 늘림).
pub fn set_symbol(rows: &mut Vec<String>, x: usize, y: usize, symbol: char) {
    while rows.len() <= y {
        rows.push(String::new());
    }
    let mut chars: Vec<char> = rows[y].chars().collect();
    if chars.len() <= x {
        chars.resize(x + 1, '.');
    }
    chars[x] = symbol;
    rows[y] = chars.into_iter().collect();
}

/// 줄 글자 하나 (없으면 `.`).
#[must_use]
pub fn symbol_at(rows: &[String], x: usize, y: usize) -> char {
    rows.get(y).and_then(|r| r.chars().nth(x)).unwrap_or('.')
}
