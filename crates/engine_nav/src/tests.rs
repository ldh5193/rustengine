use glam::DVec2;

use crate::NavGrid;

/// `#` = 막힘. 칸 10, 왼쪽 위 = (0, 0).
fn grid(rows: &[&str]) -> NavGrid {
    NavGrid {
        width: rows[0].len(),
        height: rows.len(),
        origin: DVec2::ZERO,
        cell: DVec2::splat(10.0),
        blocked: rows
            .iter()
            .flat_map(|r| r.chars().map(|c| c == '#'))
            .collect(),
    }
}

fn at(x: f64, y: f64) -> DVec2 {
    DVec2::new(x * 10.0 + 5.0, -(y * 10.0 + 5.0))
}

#[test]
fn open_field_is_one_straight_segment() {
    let g = grid(&["......", "......", "......"]);
    let path = g.find_path(at(0.0, 0.0), at(5.0, 2.0));
    assert_eq!(
        path.as_ref().map(|p| p.points.clone()),
        Some(vec![at(5.0, 2.0)])
    );
}

#[test]
fn goes_around_a_wall_and_never_cuts_corners() {
    let g = grid(&["..#...", "..#...", "..#...", "......"]);
    let path = g.find_path(at(0.0, 0.0), at(5.0, 0.0));
    let Some(path) = path else {
        panic!("벽 아래로 돌아갈 수 있다");
    };
    let mut from = at(0.0, 0.0);
    for p in &path.points {
        assert!(g.clear(from, *p), "{from} → {p} 가 벽을 지난다");
        from = *p;
    }
    assert!(
        path.points.iter().any(|p| p.y < -30.0),
        "맨 아래 줄로 돌아감: {:?}",
        path.points
    );
    assert!(path.length < 90.0, "돌아가는 최단 길: {}", path.length);
}

#[test]
fn walled_off_goal_and_blocked_cells_have_no_path() {
    let g = grid(&["..#...", "..#...", "..#..."]);
    assert_eq!(g.find_path(at(0.0, 0.0), at(5.0, 0.0)), None);
    assert_eq!(g.find_path(at(0.0, 0.0), at(2.0, 0.0)), None, "목표가 벽");
    assert_eq!(
        g.find_path(at(0.0, 0.0), DVec2::new(500.0, 0.0)),
        None,
        "격자 밖"
    );
}

#[test]
fn diagonal_squeeze_between_two_blocks_is_refused() {
    let g = grid(&["#.", ".#"]);
    assert_eq!(g.find_path(at(1.0, 0.0), at(0.0, 1.0)), None);
}
