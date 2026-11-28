use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::{Commands, Component, Entity, With, Without, World};

#[derive(Debug, PartialEq, Clone, Copy)]
struct Pos(f32);
impl Component for Pos {}

#[derive(Debug, PartialEq, Clone, Copy)]
struct Vel(f32);
impl Component for Vel {}

#[derive(Debug, PartialEq)]
struct Frozen;
impl Component for Frozen {}

/// drop 횟수를 세는 컴포넌트: 아키타입 이동·삭제에서 값이 새거나 두 번 drop되지 않는지 확인.
struct Tracked(Arc<AtomicUsize>);
impl Component for Tracked {}
impl Drop for Tracked {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

#[test]
fn spawn_get_and_mutate() {
    let mut world = World::new();
    let e = world.spawn((Pos(1.0), Vel(2.0)));
    assert_eq!(world.get::<Pos>(e), Some(&Pos(1.0)));
    world.get_mut::<Vel>(e).unwrap().0 = 5.0;
    assert_eq!(world.get::<Vel>(e), Some(&Vel(5.0)));
    assert_eq!(world.entity_count(), 1);
}

#[test]
fn stale_entity_id_is_rejected_after_slot_reuse() {
    let mut world = World::new();
    let old = world.spawn(Pos(1.0));
    assert!(world.despawn(old));
    let new = world.spawn(Pos(2.0));
    assert_eq!(old.index(), new.index(), "슬롯은 재사용된다");
    assert_ne!(old.generation(), new.generation(), "세대는 달라진다");
    assert_eq!(
        world.get::<Pos>(old),
        None,
        "옛 ID로는 새 엔티티에 접근할 수 없다"
    );
    assert_eq!(world.get::<Pos>(new), Some(&Pos(2.0)));
    assert!(!world.despawn(old), "이미 죽은 ID 삭제는 false");
}

#[test]
fn despawn_fixes_location_of_swapped_entity() {
    let mut world = World::new();
    let a = world.spawn(Pos(1.0));
    let b = world.spawn(Pos(2.0));
    let c = world.spawn(Pos(3.0));
    world.despawn(a); // c가 a의 행으로 옮겨진다
    assert_eq!(world.get::<Pos>(b), Some(&Pos(2.0)));
    assert_eq!(world.get::<Pos>(c), Some(&Pos(3.0)));
}

#[test]
fn insert_and_remove_move_between_archetypes_keeping_data() {
    let mut world = World::new();
    let a = world.spawn(Pos(1.0));
    let b = world.spawn(Pos(2.0));
    assert!(world.insert(a, Vel(10.0)));
    assert_eq!(world.get::<Pos>(a), Some(&Pos(1.0)));
    assert_eq!(world.get::<Vel>(a), Some(&Vel(10.0)));
    assert_eq!(
        world.get::<Pos>(b),
        Some(&Pos(2.0)),
        "이동 후 남은 엔티티 위치도 맞아야 함"
    );

    assert_eq!(world.remove::<Vel>(a), Some(Vel(10.0)));
    assert!(!world.has::<Vel>(a));
    assert_eq!(world.get::<Pos>(a), Some(&Pos(1.0)));
    assert_eq!(world.remove::<Vel>(a), None);
}

#[test]
fn insert_existing_component_replaces_value() {
    let mut world = World::new();
    let e = world.spawn(Pos(1.0));
    let archetypes = world.archetypes().len();
    world.insert(e, Pos(9.0));
    assert_eq!(world.get::<Pos>(e), Some(&Pos(9.0)));
    assert_eq!(
        world.archetypes().len(),
        archetypes,
        "교체는 아키타입을 바꾸지 않는다"
    );
}

#[test]
fn query_iterates_matching_archetypes_and_mutates() {
    let mut world = World::new();
    world.spawn((Pos(0.0), Vel(1.0)));
    world.spawn((Pos(0.0), Vel(2.0), Frozen));
    world.spawn(Pos(100.0)); // Vel 없음 → 제외

    for (pos, vel) in world.query::<(&mut Pos, &Vel)>() {
        pos.0 += vel.0;
    }
    let mut values: Vec<f32> = world.query::<&Pos>().map(|p| p.0).collect();
    values.sort_by(f32::total_cmp);
    assert_eq!(values, vec![1.0, 2.0, 100.0]);
}

#[test]
fn query_filters_with_and_without() {
    let mut world = World::new();
    let moving = world.spawn((Pos(0.0), Vel(1.0)));
    let frozen = world.spawn((Pos(0.0), Vel(1.0), Frozen));

    let found: Vec<Entity> = world
        .query_filtered::<Entity, (With<Vel>, Without<Frozen>)>()
        .collect();
    assert_eq!(found, vec![moving]);
    let found: Vec<Entity> = world.query_filtered::<Entity, With<Frozen>>().collect();
    assert_eq!(found, vec![frozen]);
}

#[test]
fn query_for_unregistered_component_is_empty() {
    let mut world = World::new();
    world.spawn(Pos(1.0));
    assert_eq!(world.query::<&Vel>().count(), 0);
}

#[test]
#[should_panic(expected = "(&mut A, &A)")]
fn query_rejects_aliasing_same_component() {
    let mut world = World::new();
    world.spawn(Pos(1.0));
    let _ = world.query::<(&mut Pos, &Pos)>().count();
}

#[test]
fn commands_are_deferred_until_apply() {
    let mut world = World::new();
    let a = world.spawn(Pos(-1.0));
    let b = world.spawn(Pos(5.0));
    let mut commands = Commands::default();
    for (entity, pos) in world.query::<(Entity, &Pos)>() {
        if pos.0 < 0.0 {
            commands.despawn(entity);
        } else {
            commands.insert(entity, Vel(1.0));
        }
    }
    commands.spawn(Pos(7.0));
    assert_eq!(world.entity_count(), 2, "적용 전에는 그대로");
    commands.apply(&mut world);
    assert!(!world.contains(a));
    assert_eq!(world.get::<Vel>(b), Some(&Vel(1.0)));
    assert_eq!(world.entity_count(), 2);
    assert!(commands.is_empty());
}

#[test]
fn every_component_value_is_dropped_exactly_once() {
    let drops = Arc::new(AtomicUsize::new(0));
    {
        let mut world = World::new();
        let a = world.spawn((Pos(0.0), Tracked(drops.clone())));
        let b = world.spawn(Tracked(drops.clone()));
        world.insert(a, Vel(1.0)); // 이동: drop 없어야 함
        world.remove::<Vel>(a); // 이동: drop 없어야 함
        assert_eq!(drops.load(Ordering::SeqCst), 0);
        world.despawn(b);
        assert_eq!(drops.load(Ordering::SeqCst), 1);
        let removed = world.remove::<Tracked>(a);
        assert_eq!(
            drops.load(Ordering::SeqCst),
            1,
            "remove는 값을 돌려줄 뿐 drop하지 않음"
        );
        drop(removed);
        assert_eq!(drops.load(Ordering::SeqCst), 2);
        world.spawn(Tracked(drops.clone()));
    } // 월드 drop → 남은 1개 drop
    assert_eq!(drops.load(Ordering::SeqCst), 3);
}

#[test]
fn resources_insert_get_replace_remove() {
    #[derive(Debug, PartialEq)]
    struct Score(u32);
    let mut world = World::new();
    assert_eq!(world.insert_resource(Score(1)), None);
    world.resource_mut::<Score>().unwrap().0 += 10;
    assert_eq!(world.insert_resource(Score(5)), Some(Score(11)));
    assert_eq!(world.remove_resource::<Score>(), Some(Score(5)));
    assert!(!world.contains_resource::<Score>());
}

#[test]
fn hierarchy_keeps_both_sides_consistent() {
    use crate::{HierarchyError, Name};
    let mut world = World::new();
    let root = world.spawn(Name::new("Root"));
    let a = world.spawn(Name::new("A"));
    let b = world.spawn(Name::new("B"));
    world.set_parent(a, root).unwrap();
    world.set_parent(b, a).unwrap();
    assert_eq!(world.children(root), &[a]);
    assert_eq!(world.parent(b), Some(a));

    assert_eq!(
        world.set_parent(root, b),
        Err(HierarchyError::Cycle {
            child: root,
            parent: b
        })
    );
    assert_eq!(world.set_parent(a, a), Err(HierarchyError::SelfParent(a)));

    world.set_parent(b, root).unwrap(); // 옮기기
    assert_eq!(world.children(a), []);
    assert_eq!(world.children(root), &[a, b]);

    world.despawn(a); // 하나만 삭제 → 부모 목록에서 빠짐
    assert_eq!(world.children(root), &[b]);

    let c = world.spawn(Name::new("C"));
    world.set_parent(c, b).unwrap();
    world.despawn_recursive(root);
    assert!(!world.contains(b) && !world.contains(c), "자손까지 삭제");
    assert_eq!(world.entity_count(), 0);
}

/// 일반 insert·remove·spawn으로 들어온 계층 컴포넌트도 불변식을 깨지 못한다.
#[test]
fn generic_insert_remove_cannot_break_hierarchy() {
    use crate::{ChildOf, Children};
    let mut world = World::new();
    let root = world.spawn(Pos(0.0));
    let first = world.spawn(Pos(0.0));
    let second = world.spawn(Pos(0.0));
    world.set_parent(first, root).unwrap();

    // 소유한 ChildOf를 얻는 유일한 길: remove. 빼면 부모 목록에서도 빠진다 (이중 등록 없음).
    let taken = world.remove::<ChildOf>(first).unwrap();
    assert_eq!(taken.parent(), root);
    assert_eq!(world.parent(first), None);
    assert_eq!(world.children(root), []);
    assert!(!world.has::<Children>(root));

    // ChildOf(root)를 root 자신에게 넣으면 자기 부모 → 거부.
    assert!(!world.insert(root, taken), "자기 자신을 부모로");
    // 일반 insert(ChildOf) = set_parent: 상대편 Children도 갱신된다.
    world.set_parent(first, root).unwrap();
    let to_root = world.remove::<ChildOf>(first).unwrap();
    assert!(world.insert(second, to_root));
    assert_eq!(world.children(root), &[second]);

    // 순환: first → root인 상태에서 root에 ChildOf(first)를 일반 insert → 거부.
    world.set_parent(first, root).unwrap();
    let helper = world.spawn(Pos(0.0));
    world.set_parent(helper, first).unwrap();
    let to_first = world.remove::<ChildOf>(helper).unwrap();
    assert!(
        !world.insert(root, to_first),
        "root → first → root 순환 거부"
    );
    assert_eq!(world.parent(root), None);
    world.set_parent(helper, first).unwrap();

    // Children을 빼면 자식들이 루트가 된다.
    let removed = world.remove::<Children>(root).unwrap();
    assert_eq!(removed.as_slice(), &[second, first]);
    assert_eq!(world.parent(first), None);
    assert_eq!(world.parent(second), None);
    // 빼낸 Children을 다시 넣는 것은 무시된다.
    assert!(!world.insert(root, removed));
    assert_eq!(world.children(root), []);

    // 스폰 번들에 든 ChildOf도 set_parent로 처리된다.
    let to_first = world.remove::<ChildOf>(helper).unwrap();
    let spawned = world.spawn((Pos(1.0), to_first));
    assert_eq!(world.parent(spawned), Some(first));
    assert_eq!(world.children(first), &[spawned]);
    assert_eq!(world.get::<Pos>(spawned), Some(&Pos(1.0)));
}

#[test]
fn commands_set_and_remove_parent() {
    let mut world = World::new();
    let p = world.spawn(Pos(0.0));
    let child = world.spawn(Pos(0.0));
    let mut commands = Commands::default();
    commands.set_parent(child, p);
    commands.apply(&mut world);
    assert_eq!(world.parent(child), Some(p));
    assert_eq!(world.children(p), &[child]);

    commands.set_parent(p, child); // 순환 → 경고만, 변화 없음
    commands.remove_parent(child);
    commands.apply(&mut world);
    assert_eq!(world.parent(p), None);
    assert_eq!(world.parent(child), None);
    assert_eq!(world.children(p), []);
}

mod system_params {
    use super::{Frozen, Pos, Vel};
    use crate::system::IntoSystem;
    use crate::{Commands, Entity, Query, Res, ResMut, With, Without, World};

    struct Dt(f32);
    #[derive(Default)]
    struct Count(usize);

    fn run<M>(world: &mut World, system: impl IntoSystem<M>) {
        let mut system = system.into_system(world);
        system.run(world);
    }

    fn movement(dt: Res<Dt>, mut q: Query<(&mut Pos, &Vel), Without<Frozen>>) {
        for (pos, vel) in &mut q {
            pos.0 += vel.0 * dt.0;
        }
    }

    #[test]
    fn res_and_query_with_filter() {
        let mut world = World::new();
        world.insert_resource(Dt(0.5));
        let a = world.spawn((Pos(0.0), Vel(2.0)));
        let b = world.spawn((Pos(0.0), Vel(2.0), Frozen));
        run(&mut world, movement);
        assert_eq!(world.get::<Pos>(a), Some(&Pos(1.0)));
        assert_eq!(world.get::<Pos>(b), Some(&Pos(0.0)), "Frozen은 제외");
        assert!(
            world.contains_resource::<Dt>(),
            "꺼냈던 리소스는 되돌려 놓는다"
        );
    }

    /// 서로 다른 컴포넌트를 쓰는 두 Query + 같은 컴포넌트를 읽는 두 Query를 한 시스템에서.
    fn two_queries(
        mut positions: Query<&mut Pos>,
        vels: Query<&Vel>,
        vels2: Query<(Entity, &Vel)>,
    ) {
        let total: f32 = vels.iter().map(|v| v.0).sum();
        for pos in &mut positions {
            pos.0 = total;
        }
        assert_eq!(vels2.iter().count(), vels.count());
        // 같은 쿼리를 두 번 순회할 수 있다
        assert_eq!(vels.iter().count(), vels.iter().count());
    }

    #[test]
    fn several_queries_share_reads_and_split_writes() {
        let mut world = World::new();
        world.spawn((Pos(0.0), Vel(1.0)));
        world.spawn((Pos(0.0), Vel(2.0)));
        world.spawn(Pos(0.0));
        run(&mut world, two_queries);
        let all: Vec<f32> = world.query::<&Pos>().map(|p| p.0).collect();
        assert_eq!(all, [3.0, 3.0, 3.0]);
    }

    fn conflicting(_a: Query<&mut Pos>, _b: Query<&Pos>) {}

    struct Leader;
    impl crate::Component for Leader {}

    /// `With`끼리는 배타적이지 않다: 둘 다 가진 엔티티가 있을 수 있다.
    fn overlapping(_a: Query<&Pos, With<Leader>>, _b: Query<&mut Pos, With<Vel>>) {}

    /// 리더의 위치를 읽고, 리더가 아닌 엔티티의 위치를 쓴다.
    fn follow(lead: Query<&Pos, With<Leader>>, mut rest: Query<(&mut Pos, &Vel), Without<Leader>>) {
        let target = lead.iter().next().map_or(0.0, |p| p.0);
        for (pos, vel) in &mut rest {
            pos.0 = target + vel.0;
        }
    }

    #[test]
    fn disjoint_filters_allow_read_and_write_of_same_component() {
        let mut world = World::new();
        world.spawn((Pos(10.0), Leader));
        world.spawn((Pos(0.0), Vel(1.0)));
        world.spawn((Pos(0.0), Vel(2.0)));
        run(&mut world, follow);
        let mut all: Vec<f32> = world.query::<&Pos>().map(|p| p.0).collect();
        all.sort_by(f32::total_cmp);
        assert_eq!(all, [10.0, 11.0, 12.0]);
    }

    #[test]
    #[should_panic(expected = "매개변수가 충돌합니다")]
    fn overlapping_filters_still_conflict() {
        let mut world = World::new();
        let _ = overlapping.into_system(&mut world);
    }

    #[test]
    #[should_panic(expected = "매개변수가 충돌합니다")]
    fn conflicting_access_fails_at_registration() {
        let mut world = World::new();
        let _ = conflicting.into_system(&mut world);
    }

    fn despawn_slow(commands: &mut Commands, q: Query<(Entity, &Vel)>, mut count: ResMut<Count>) {
        for (e, v) in &q {
            if v.0 < 1.5 {
                commands.despawn(e);
                count.0 += 1;
            }
        }
    }

    #[test]
    fn commands_apply_after_system_and_get_works() {
        let mut world = World::new();
        world.insert_resource(Count::default());
        let slow = world.spawn((Pos(0.0), Vel(1.0)));
        let fast = world.spawn((Pos(0.0), Vel(2.0)));
        run(&mut world, despawn_slow);
        assert!(!world.contains(slow) && world.contains(fast));
        assert_eq!(world.resource::<Count>().map(|c| c.0), Some(1));

        run(
            &mut world,
            move |mut q: Query<&mut Pos, With<Vel>>, read: Query<&Vel>| {
                q.get_mut(fast).unwrap().0 = 9.0;
                assert!(q.get_mut(slow).is_none());
                assert_eq!(read.get(fast).map(|v| v.0), Some(2.0));
                assert!(q.single_mut().is_some());
            },
        );
        assert_eq!(world.get::<Pos>(fast), Some(&Pos(9.0)));
    }

    #[test]
    fn missing_resource_skips_the_system() {
        let mut world = World::new();
        let e = world.spawn((Pos(0.0), Vel(1.0)));
        run(&mut world, movement); // Dt 없음 → 건너뜀
        assert_eq!(world.get::<Pos>(e), Some(&Pos(0.0)));
    }

    #[test]
    fn exclusive_systems_still_work() {
        let mut world = World::new();
        run(&mut world, |w: &mut World| {
            w.spawn(Pos(1.0));
        });
        assert_eq!(world.entity_count(), 1);
    }
}
