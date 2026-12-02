use std::collections::HashMap;

use crate::{CHUNK, EMPTY, Grid, TileLayer, TileLegend, Tilemap};

fn map(rows: &[&str]) -> Tilemap {
    Tilemap {
        legend: vec![
            TileLegend {
                symbol: "#".into(),
                frame: 0,
            },
            TileLegend {
                symbol: "=".into(),
                frame: 1,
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
        g.solid_rects(0, 0),
        [(0, 0, 2, 3), (2, 2, 2, 1), (3, 3, 1, 1)],
        "L자 = 2개 + 따로 떨어진 칸"
    );
}

#[test]
fn rects_stay_inside_their_chunk() {
    let wide = "#".repeat(CHUNK + 4);
    let g = grid(&[&wide]);
    assert_eq!(g.solid_rects(0, 0), [(0, 0, CHUNK, 1)]);
    assert_eq!(g.solid_rects(1, 0), [(CHUNK, 0, 4, 1)]);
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
        Err("범례에 없는 글자 `?`".to_owned())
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
