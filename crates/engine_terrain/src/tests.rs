use glam::Vec2;

use crate::{Terrain, TerrainData, chunk_center, chunk_mesh, decode_heights, encode_heights};

fn flat(side: usize) -> Terrain {
    Terrain {
        size: Vec2::splat(10.0),
        height: 4.0,
        data: TerrainData {
            side,
            heights: vec![0.0; side * side],
            splat: vec![[1.0, 0.0, 0.0, 0.0]; side * side],
            ..TerrainData::default()
        },
        ..Terrain::default()
    }
}

#[test]
fn raising_a_brush_lifts_the_center_most_and_heights_interpolate() {
    let mut t = flat(11);
    let touched = t.brush((5.0, 5.0), 3.0, |h, w| h + 0.5 * w);
    assert!(touched > 20);
    let center = t.height_at(5.0, 5.0).unwrap_or_default();
    assert!(
        (center - 2.0).abs() < 1e-4,
        "가운데 = 0.5 × 높이 4: {center}"
    );
    let edge = t.height_at(7.5, 5.0).unwrap_or_default();
    assert!(edge > 0.0 && edge < center, "가장자리는 덜: {edge}");
    assert_eq!(t.height_at(0.5, 0.5), Some(0.0), "붓 밖은 그대로");
    assert_eq!(t.height_at(11.0, 5.0), None, "지형 밖");
    let half = t.height_at(5.5, 5.0).unwrap_or_default();
    let (a, b) = (
        t.height_at(5.0, 5.0).unwrap_or_default(),
        t.height_at(6.0, 5.0).unwrap_or_default(),
    );
    assert!((half - f32::midpoint(a, b)).abs() < 1e-4, "칸 사이는 선형");
}

#[test]
fn painting_moves_weight_to_the_layer_and_keeps_the_sum() {
    let mut t = flat(5);
    t.paint((5.0, 5.0), 3.0, 2, 1.0);
    let w = t.data.splat[2 * 5 + 2];
    assert!(w[2] > 0.99 && w[0] < 0.01, "{w:?}");
    for w in &t.data.splat {
        assert!((w.iter().sum::<f32>() - 1.0).abs() < 1e-4);
    }
}

#[test]
fn heights_survive_a_sixteen_bit_png_round_trip() {
    let heights: Vec<f32> = (0..16u8).map(|i| f32::from(i) / 15.0).collect();
    let bytes = encode_heights(4, &heights).unwrap_or_default();
    let (side, back) = decode_heights(&bytes).unwrap_or_default();
    assert_eq!(side, 4);
    for (a, b) in heights.iter().zip(&back) {
        assert!((a - b).abs() < 1e-4, "16비트 정밀도: {a} → {b}");
    }
}

#[test]
fn coarser_chunk_meshes_keep_surface_heights_and_add_skirts() {
    let mut t = flat(33);
    t.chunk = 32;
    t.brush((5.0, 5.0), 4.0, |h, w| h + 0.5 * w);
    let full = chunk_mesh(&t, (0, 0), 1);
    let coarse = chunk_mesh(&t, (0, 0), 4);
    assert!(
        coarse.indices.len() * 8 < full.indices.len(),
        "간격 4 = 삼각형 약 1/16"
    );
    let origin = chunk_center(&t, (0, 0));
    for p in coarse.positions.iter().take(9 * 9) {
        let h = t
            .height_at(p[0] + origin.x, p[2] + origin.z)
            .unwrap_or(f32::NAN);
        assert!((p[1] - h).abs() < 1e-4, "윗면 정점은 높이 맵 그대로");
    }
    let lowest = coarse
        .positions
        .iter()
        .map(|p| p[1])
        .fold(f32::INFINITY, f32::min);
    assert!(lowest < -0.4, "가장자리 치마가 아래로: {lowest}");
}
