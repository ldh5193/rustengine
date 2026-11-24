//! 넓은 단계: 균일 격자로 "겹칠 수도 있는 쌍"만 추린다 (모든 쌍 O(n²) 대신).
//!
//! 2D 게임의 물체 크기는 대개 비슷해서 균일 격자가 단순하고 빠르다. 칸보다 훨씬 큰 물체(바닥·벽)는
//! 격자에 넣지 않고 모든 물체와 따로 짝짓는다. UE Chaos의 넓은 단계(AABB 트리)에 해당.

use std::collections::HashMap;

use crate::geometry::Aabb;

/// 한 물체가 차지할 수 있는 최대 칸 수. 넘으면 "큰 물체"로 따로 다룬다.
const MAX_CELLS: i64 = 16;

/// 균일 격자. 프레임 사이에 버퍼를 재사용한다.
#[derive(Debug, Default)]
pub(crate) struct Grid {
    cells: HashMap<(i64, i64), Vec<u32>>,
    /// 이번 단계에 쓴 칸 (넣은 순서 = 결정적)
    used: Vec<(i64, i64)>,
    big: Vec<u32>,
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
    pub(crate) fn pairs(&mut self, aabbs: &[Aabb], cell_size: f64, out: &mut Vec<(u32, u32)>) {
        for &key in &self.used {
            if let Some(list) = self.cells.get_mut(&key) {
                list.clear();
            }
        }
        self.used.clear();
        self.big.clear();
        // 지나간 칸이 너무 많이 쌓이면 비운다 (메모리)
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
                    out.push((a.min(b), a.max(b)));
                }
            }
        }
        let count = u32::try_from(aabbs.len()).unwrap_or(u32::MAX);
        for &big in &self.big {
            for other in 0..count {
                if other != big {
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
            aabb(8.0, 0.0, 5.0),    // 0과 겹침, 칸 경계를 넘음
            aabb(100.0, 0.0, 5.0),  // 혼자
            aabb(0.0, 0.0, 1000.0), // 큰 물체: 모두와 겹침
        ];
        let mut grid = Grid::default();
        let mut pairs = Vec::new();
        grid.pairs(&boxes, 16.0, &mut pairs);
        assert_eq!(pairs, [(0, 1), (0, 3), (1, 3), (2, 3)]);
        // 재사용해도 같은 결과
        grid.pairs(&boxes, 16.0, &mut pairs);
        assert_eq!(pairs, [(0, 1), (0, 3), (1, 3), (2, 3)]);
    }
}
