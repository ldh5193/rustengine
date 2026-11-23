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
#[should_panic(expected = "같은 컴포넌트를 두 번")]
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
