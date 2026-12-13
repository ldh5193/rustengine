use std::collections::HashMap;

use crate::chunks::{TileFrames, cell_frame};
use crate::{CHUNK, EMPTY, Grid, TileLayer, TileLegend, Tilemap};

fn map(rows: &[&str]) -> Tilemap {
    Tilemap {
        legend: vec![
            TileLegend {
                symbol: "#".into(),
                frame: 0,
                ..TileLegend::default()
            },
            TileLegend {
                symbol: "=".into(),
                frame: 1,
                ..TileLegend::default()
            },
        ],
        layers: vec![TileLayer {
            name: "ground".into(),
            collision: true,
            rows: rows.iter().map(|r| (*r).to_owned()).collect(),
            ..TileLayer::default()
        }],
        ..Tilemap::default()
    }
}

fn grid(rows: &[&str]) -> Grid {
    let symbols = HashMap::from([('#', 0), ('=', 1)]);
    let rows: Vec<String> = rows.iter().map(|r| (*r).to_owned()).collect();
    Grid::decode(&rows, &symbols).0
}

#[test]
fn solid_cells_merge_into_few_rectangles() {
    let g = grid(&["##..", "##..", "####", "...="]);
    assert_eq!(
        g.solid_rects(0, 0, &|_| true),
        [(0, 0, 2, 3), (2, 2, 2, 1), (3, 3, 1, 1)],
        "L자 = 2개 + 따로 떨어진 칸"
    );
}

#[test]
fn rects_stay_inside_their_chunk() {
    let wide = "#".repeat(CHUNK + 4);
    let g = grid(&[&wide]);
    assert_eq!(g.solid_rects(0, 0, &|_| true), [(0, 0, CHUNK, 1)]);
    assert_eq!(g.solid_rects(1, 0, &|_| true), [(CHUNK, 0, 4, 1)]);
}

#[test]
fn setting_outside_grows_rows_and_grid() {
    let mut m = map(&["#"]);
    m.cache.0 = Some(Box::new(m.decode()));
    assert_eq!(m.set_tile(0, 3, 2, '='), Ok(()));
    assert_eq!(m.layers[0].rows, ["#", "", "...="]);
    let state = m.cache.0.as_deref().map(|s| &s.layers[0]);
    assert_eq!(
        state.map(|l| (l.grid.width, l.grid.height, l.grid.get(3, 2))),
        Some((4, 3, 1))
    );
    assert_eq!(
        m.set_tile(0, 0, 0, '?'),
        Err(crate::TilemapError::UnknownSymbol('?'))
    );
    assert_eq!(m.set_tile(0, 0, 0, '.'), Ok(()));
    assert_eq!(m.tile(0, 0, 0), '.');
}

#[test]
fn editing_marks_only_the_touched_chunk() {
    let row = "#".repeat(CHUNK * 3);
    let mut m = map(&[&row]);
    let mut state = m.decode();
    state.layers[0].dirty.clear();
    m.cache.0 = Some(Box::new(state));
    assert_eq!(m.fill(0, CHUNK + 1, 0, 2, 1, '='), Ok(()));
    let dirty: Vec<_> = m
        .cache
        .0
        .as_deref()
        .map_or_else(Vec::new, |s| s.layers[0].dirty.iter().copied().collect());
    assert_eq!(dirty, [(1, 0)]);
}

#[test]
fn unknown_symbols_and_bad_legend_are_reported() {
    let mut m = map(&["#x"]);
    m.legend.push(TileLegend {
        symbol: "ab".into(),
        frame: 2,
        ..TileLegend::default()
    });
    let state = m.decode();
    assert_eq!(state.layers[0].grid.get(1, 0), EMPTY);
    assert_eq!(
        state.errors,
        [
            "legend[2]: 글자 하나여야 합니다 (`ab`)",
            "층 `ground` (1, 0): 범례에 없는 글자 `x`"
        ]
    );
}

#[test]
fn auto_tiles_pick_frames_by_same_neighbors_and_animated_tiles_cycle() {
    let auto = TileFrames::of(&TileLegend {
        auto: (100..116).collect(),
        ..TileLegend::default()
    });
    let water = TileFrames::of(&TileLegend {
        frames: vec![5, 6, 7],
        fps: 4.0,
        ..TileLegend::default()
    });
    let g = grid(&["##=", "#.="]);
    let tiles = [auto, water.clone()];
    let ticks = [0, water.tick(0.3)];
    let frame = |x, y| cell_frame(&tiles, &ticks, &g, (x, y), g.get(x, y));
    assert_eq!(frame(0, 0), Some((100 + 2 + 4, false)), "오른쪽 + 아래");
    assert_eq!(
        frame(1, 0),
        Some((100 + 8, false)),
        "왼쪽만 (오른쪽은 다른 글자)"
    );
    assert_eq!(
        frame(0, 1),
        Some((100 + 1, false)),
        "위만 (맵 밖은 다른 칸)"
    );
    assert_eq!(
        frame(2, 0),
        Some((6, true)),
        "0.3초 × 4fps = 두 번째 프레임"
    );
    assert_eq!(water.tick(0.8), 3);
}
