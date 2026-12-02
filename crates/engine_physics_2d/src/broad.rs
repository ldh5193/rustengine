//! 넓은 단계: 균일 격자로 겹칠 수도 있는 쌍만 추린다. 칸보다 훨씬 큰 물체는 따로 짝짓는다.

use std::collections::HashMap;

use crate::geometry::Aabb;

/// 한 물체가 차지할 수 있는 최대 칸 수 (넘으면 큰 물체).
const MAX_CELLS: i64 = 16;

/// 균일 격자 (프레임 사이에 버퍼 재사용).
#[derive(Debug, Default)]
pub(crate) struct Grid {
    cells: HashMap<(i64, i64), Vec<u32>>,
    /// 이번 단계에 쓴 칸 (넣은 순서 = 결정적)
    used: Vec<(i64, i64)>,
    big: Vec<u32>,
    movers: Vec<u32>,
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "격자 좌표: 월드 범위 / 칸 크기는 i64에 충분히 들어간다"
)]
fn cell_of(v: f64, size: f64) -> i64 {
    (v / size).floor() as i64
}

impl Grid {
    /// 모든 물체를 넣고 후보 쌍(작은 번호, 큰 번호)을 정렬·중복 제거해 `out`에 채운다.
    /// 둘 다 `fixed`(움직이지 않는 강체)인 쌍은 만들지 않는다.
    pub(crate) fn pairs(
        &mut self,
        aabbs: &[Aabb],
        fixed: &[bool],
        cell_size: f64,
        out: &mut Vec<(u32, u32)>,
    ) {
        let both_fixed = |a: u32, b: u32| {
            fixed.get(a as usize) == Some(&true) && fixed.get(b as usize) == Some(&true)
        };
        for &key in &self.used {
            if let Some(list) = self.cells.get_mut(&key) {
                list.clear();
            }
        }
        self.used.clear();
        self.big.clear();
        if self.cells.len() > 4096 + aabbs.len() * 8 {
            self.cells.clear();
        }
        out.clear();
        let size = cell_size.max(1e-6);
        for (index, aabb) in aabbs.iter().enumerate() {
            let Ok(index) = u32::try_from(index) else {
                break;
            };
            let (x0, x1) = (cell_of(aabb.min.x, size), cell_of(aabb.max.x, size));
            let (y0, y1) = (cell_of(aabb.min.y, size), cell_of(aabb.max.y, size));
            if (x1 - x0 + 1).saturating_mul(y1 - y0 + 1) > MAX_CELLS {
                self.big.push(index);
                continue;
            }
            for x in x0..=x1 {
                for y in y0..=y1 {
                    let list = self.cells.entry((x, y)).or_default();
                    if list.is_empty() {
                        self.used.push((x, y));
                    }
                    list.push(index);
                }
            }
        }
        for key in &self.used {
            let Some(list) = self.cells.get(key) else {
                continue;
            };
            for (n, &a) in list.iter().enumerate() {
                for &b in &list[n + 1..] {
                    if !both_fixed(a, b) {
                        out.push((a.min(b), a.max(b)));
                    }
                }
            }
        }
        let count = u32::try_from(aabbs.len()).unwrap_or(u32::MAX);
        self.movers.clear();
        self.movers
            .extend((0..count).filter(|&i| fixed.get(i as usize) != Some(&true)));
        for &big in &self.big {
            let Some(area) = aabbs.get(big as usize) else {
                continue;
            };
            let candidates: &mut dyn Iterator<Item = u32> =
                if fixed.get(big as usize) == Some(&true) {
                    &mut self.movers.iter().copied()
                } else {
                    &mut (0..count)
                };
            for other in candidates {
                if other != big
                    && !both_fixed(big, other)
                    && aabbs.get(other as usize).is_some_and(|o| o.overlaps(area))
                {
                    out.push((big.min(other), big.max(other)));
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        out.retain(|&(a, b)| {
            let (Some(a), Some(b)) = (aabbs.get(a as usize), aabbs.get(b as usize)) else {
                return false;
            };
            a.overlaps(b)
        });
    }
}

#[cfg(test)]
mod tests {
    use glam::DVec2;

    use super::*;

    fn aabb(x: f64, y: f64, h: f64) -> Aabb {
        Aabb {
            min: DVec2::new(x - h, y - h),
            max: DVec2::new(x + h, y + h),
        }
    }

    #[test]
    fn finds_exactly_the_overlapping_pairs() {
        let boxes = [
            aabb(0.0, 0.0, 5.0),
            aabb(8.0, 0.0, 5.0),
            aabb(100.0, 0.0, 5.0),
            aabb(0.0, 0.0, 1000.0),
        ];
        let mut grid = Grid::default();
        let mut pairs = Vec::new();
        grid.pairs(&boxes, &[], 16.0, &mut pairs);
        assert_eq!(pairs, [(0, 1), (0, 3), (1, 3), (2, 3)]);
        grid.pairs(&boxes, &[], 16.0, &mut pairs);
        assert_eq!(pairs, [(0, 1), (0, 3), (1, 3), (2, 3)]);
    }

    #[test]
    fn fixed_bodies_never_pair_with_each_other() {
        let boxes = [
            aabb(0.0, 0.0, 5.0),
            aabb(8.0, 0.0, 5.0),
            aabb(0.0, 0.0, 1000.0),
        ];
        let mut pairs = Vec::new();
        Grid::default().pairs(&boxes, &[true, false, true], 16.0, &mut pairs);
        assert_eq!(pairs, [(0, 1), (1, 2)]);
    }
}
