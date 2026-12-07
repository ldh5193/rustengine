use glam::{DVec3, Vec3};

use crate::NavMesh3d;
use crate::mesh::bake;

/// 축 정렬 상자들 (윗면만 바닥, 옆면은 벽) 위로 쏘는 해석적 광선.
fn boxes(
    list: &'static [([f64; 3], [f64; 3])],
) -> impl Fn(DVec3, bool, f32) -> Option<(f32, Vec3)> {
    move |o, up, max| {
        let mut best: Option<(f32, Vec3)> = None;
        for (lo, hi) in list {
            if o.x < lo[0] || o.x > hi[0] || o.z < lo[2] || o.z > hi[2] {
                continue;
            }
            #[expect(clippy::cast_possible_truncation, reason = "시험 거리")]
            let hit = if o.y > lo[1] && o.y < hi[1] {
                Some(if up {
                    ((hi[1] - o.y) as f32, Vec3::Y)
                } else {
                    ((o.y - lo[1]) as f32, Vec3::NEG_Y)
                })
            } else if up {
                (lo[1] > o.y).then(|| ((lo[1] - o.y) as f32, Vec3::NEG_Y))
            } else {
                (hi[1] < o.y).then(|| ((o.y - hi[1]) as f32, Vec3::Y))
            };
            if let Some((d, n)) = hit
                && d <= max
                && best.is_none_or(|(b, _)| d < b)
            {
                best = Some((d, n));
            }
        }
        best
    }
}

fn nav(size: f32) -> NavMesh3d {
    NavMesh3d {
        size: Vec3::new(size, 6.0, size),
        cell: 0.25,
        agent_radius: 0.25,
        ..NavMesh3d::default()
    }
}

const FLOOR: ([f64; 3], [f64; 3]) = ([0.0, -1.0, 0.0], [10.0, 0.0, 10.0]);

#[test]
fn bridge_gives_two_floors_and_wall_blocks() {
    static SCENE: [([f64; 3], [f64; 3]); 3] = [
        FLOOR,
        ([2.0, 2.4, 2.0], [8.0, 2.6, 4.0]),
        ([4.8, 0.01, 5.0], [5.2, 3.0, 10.0]),
    ];
    let n = nav(10.0);
    let data = bake(&n, DVec3::new(0.0, -0.5, 0.0), &boxes(&SCENE));
    let col = data.column(20, 12).expect("다리 아래 칸");
    let ys: Vec<f32> = col.iter().map(|&i| data.spans[i as usize].y).collect();
    assert_eq!(ys.len(), 2, "다리 위와 아래 바닥 둘: {ys:?}");
    assert!(ys.iter().all(|&y| (y - 2.6).abs() < 1e-3 || y.abs() < 1e-3));
    let wall = data.column(19, 30).expect("벽 칸");
    assert!(
        wall.iter().all(|&i| !data.spans[i as usize].walkable),
        "벽 위는 좁아서 못 선다: {:?}",
        wall.iter()
            .map(|&i| data.spans[i as usize])
            .collect::<Vec<_>>()
    );
    let p = data
        .find_path(
            &n,
            DVec3::new(0.0, -0.5, 0.0),
            DVec3::new(3.0, 0.0, 8.0),
            DVec3::new(7.0, 0.0, 8.0),
        )
        .expect("벽을 돌아가는 길");
    assert!(
        p.points.iter().any(|q| q.z < 5.0 - 0.2),
        "벽 끝(z 5)을 돌아감: {:?}",
        p.points
    );
    assert!(p.length > 4.0 + 1.0);
}

#[test]
fn climbable_steps_connect_but_tall_ledge_does_not() {
    static SCENE: [([f64; 3], [f64; 3]); 4] = [
        FLOOR,
        ([4.0, 0.0, 0.0], [5.0, 0.3, 10.0]),
        ([5.0, 0.0, 0.0], [10.0, 0.6, 5.0]),
        ([5.0, 0.0, 5.0], [10.0, 1.2, 10.0]),
    ];
    let n = nav(10.0);
    let min = DVec3::new(0.0, -0.5, 0.0);
    let data = bake(&n, min, &boxes(&SCENE));
    let up = data
        .find_path(
            &n,
            min,
            DVec3::new(1.0, 0.0, 2.0),
            DVec3::new(8.0, 0.6, 2.0),
        )
        .expect("0.3 m 턱 두 번 = 오를 수 있음");
    assert!((up.points.last().expect("끝").y - 0.6).abs() < 1e-3);
    assert!(
        data.find_path(
            &n,
            min,
            DVec3::new(1.0, 0.0, 8.0),
            DVec3::new(8.0, 1.2, 8.0)
        )
        .is_none(),
        "0.6 m 턱 위 1.2 m 단은 오를 수 없다"
    );
}
