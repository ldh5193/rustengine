//! 문서 편집·Undo·저장 형식 테스트 (창·GPU 없이).

use engine_reflect::{Value, ron};
use engine_scene::SceneDoc;

use crate::doc::{EditOp, EditorDoc, History};
use crate::schema::{EditorSchema, empty_schema, normalize};
use crate::text::render_preserving;

const SCENE: &str = r#"(
    format: 1,
    // 손으로 쓴 주석
    entities: {
        "player": (
            components: {
                "Name": ("Player"),
                "Transform": (translation: (x: 0.0, y: -60.0, z: 2.0)),
            },
        ),
        // 칼은 플레이어의 자식
        "player/sword": (
            parent: "player",
            components: {"Name": ("Sword")},
        ),
        "slime": (
            components: {
                "Name": ("Slime"),
            },
        ),
    },
)
"#;

fn doc() -> EditorDoc {
    let scene = match SceneDoc::parse(SCENE) {
        Ok(s) => s,
        Err(e) => panic!("테스트 씬: {e}"),
    };
    EditorDoc {
        source: Some((SCENE.to_owned(), scene.clone())),
        scene,
        ..EditorDoc::default()
    }
}

fn value(text: &str) -> Value {
    match ron::from_str(text) {
        Ok(v) => v,
        Err(e) => panic!("{text}: {e}"),
    }
}

#[test]
fn set_component_undo_redo_round_trip() {
    let mut doc = doc();
    let mut history = History::default();
    let original = doc.scene.clone();
    let op = EditOp::SetComponent {
        key: "slime".into(),
        name: "Health".into(),
        value: Some(value("(current: 5.0)")),
    };
    assert!(history.apply(&mut doc, "체력 붙이기", op).is_ok());
    assert!(doc.component("slime", "Health").is_some());
    assert!(doc.dirty());
    assert_eq!(history.undo(&mut doc).as_deref(), Some("체력 붙이기"));
    assert_eq!(doc.scene, original);
    assert!(!doc.dirty(), "되돌리면 저장한 내용과 같다");
    assert!(history.redo(&mut doc).is_some());
    assert!(doc.component("slime", "Health").is_some());
}

#[test]
fn gesture_merges_into_one_undo() {
    let mut doc = doc();
    let mut history = History::default();
    let original = doc.scene.clone();
    for x in [1.0, 2.0, 3.0] {
        let op = EditOp::SetComponent {
            key: "player".into(),
            name: "Transform".into(),
            value: Some(value(&format!("(translation: (x: {x:.1}))"))),
        };
        assert!(
            history
                .apply_gesture(&mut doc, "이동", "player/Transform", op)
                .is_ok()
        );
    }
    history.end_gesture();
    assert_eq!(history.labels().0, ["이동"]);
    assert!(history.undo(&mut doc).is_some());
    assert_eq!(doc.scene, original, "끌기 한 번 = Undo 한 번");
}

#[test]
fn remove_subtree_and_undo_restores_order_and_parent() {
    let mut doc = doc();
    let mut history = History::default();
    let original = doc.scene.clone();
    let op = doc.remove_subtree("player");
    assert!(history.apply(&mut doc, "지우기", op).is_ok());
    assert_eq!(doc.scene.entities.len(), 1);
    assert!(history.undo(&mut doc).is_some());
    assert_eq!(doc.scene, original);
}

#[test]
fn duplicate_copies_children_with_new_keys() {
    let mut doc = doc();
    let mut history = History::default();
    let Some((op, root)) = doc.duplicate_subtree("player") else {
        panic!("복제 연산이 없음");
    };
    assert!(history.apply(&mut doc, "복제", op).is_ok());
    assert_eq!(root, "player_2");
    let sword = doc.children("player_2");
    assert_eq!(sword, ["player/sword_2"]);
    assert_eq!(doc.children("player"), ["player/sword"], "원본은 그대로");
}

#[test]
fn reparent_rejects_cycles() {
    let mut doc = doc();
    let op = EditOp::SetParent {
        key: "player".into(),
        parent: Some("player/sword".into()),
    };
    let before = doc.scene.clone();
    assert!(doc.apply(op).is_err(), "자손을 부모로 둘 수 없다");
    assert_eq!(doc.scene, before, "실패하면 그대로");
}

#[test]
fn batch_failure_leaves_doc_untouched() {
    let mut doc = doc();
    let before = doc.scene.clone();
    let op = EditOp::Batch(vec![
        EditOp::RemoveEntity {
            key: "slime".into(),
        },
        EditOp::RemoveEntity {
            key: "없음".into()
        },
    ]);
    assert!(doc.apply(op).is_err());
    assert_eq!(doc.scene, before);
}

#[test]
fn saving_keeps_untouched_entities_byte_for_byte() {
    let mut doc = doc();
    let op = EditOp::SetComponent {
        key: "slime".into(),
        name: "Name".into(),
        value: Some(value("(\"Big Slime\")")),
    };
    assert!(doc.apply(op).is_ok());
    let text = doc.to_text();
    assert!(text.contains("Big Slime"));
    let changed: Vec<(&str, &str)> = SCENE
        .lines()
        .zip(text.lines())
        .filter(|(a, b)| a != b)
        .collect();
    assert_eq!(changed.len(), 1, "바뀐 줄은 이름 한 줄: {changed:?}");
    match SceneDoc::parse(&text) {
        Ok(parsed) => assert_eq!(parsed, doc.scene),
        Err(e) => panic!("저장한 텍스트를 다시 읽지 못함: {e}"),
    }
}

#[test]
fn preserving_falls_back_when_original_is_unusual() {
    let one_line = "(format: 1, entities: {\"a\": (components: {})})";
    let before = match SceneDoc::parse(one_line) {
        Ok(s) => s,
        Err(e) => panic!("{e}"),
    };
    let text = render_preserving(one_line, &before, &before);
    assert_eq!(SceneDoc::parse(&text).ok(), Some(before));
}

#[test]
fn stored_strips_defaults_even_from_reflected_f32() {
    let mut schema = empty_schema();
    schema.components.insert(
        "Health".into(),
        engine_scene::schema::ComponentSchema {
            type_key: "Health".into(),
            default: "(current: 100.0, max: 100.0)".into(),
        },
    );
    let schema = EditorSchema::new(schema, "test");
    let full = Value::Struct(vec![
        ("current".into(), Value::F32(50.0)),
        ("max".into(), Value::F32(100.0)),
    ]);
    let stored = schema.stored("Health", &full);
    assert_eq!(ron::to_string(&stored), "(current: 50.0)");
    assert_eq!(normalize(&Value::F32(0.45)), Value::F64(0.45));
}

#[test]
fn unique_keys_skip_existing() {
    let doc = doc();
    assert_eq!(doc.unique_key("slime"), "slime_2");
    assert_eq!(doc.unique_key("new"), "new");
}

mod gizmo {
    use engine_transform::{GlobalTransform, Transform};
    use engine_ui::egui;
    use glam::{DVec3, Quat, Vec3};

    use crate::viewport::{
        EditorCamera, GizmoDrag, GizmoMode, Handle, Projection, ViewMode, drag_transform,
    };

    fn proj_2d(zoom: f32) -> Projection {
        let camera = EditorCamera {
            zoom,
            ..EditorCamera::default()
        };
        Projection::new(&camera, egui::vec2(800.0, 600.0))
    }

    fn drag(mode: GizmoMode, handle: Handle, parent: GlobalTransform) -> GizmoDrag {
        let local = Transform::from_xyz(10.0, 20.0, 0.0);
        GizmoDrag {
            key: "e".into(),
            handle,
            mode,
            start_mouse: egui::pos2(400.0, 300.0),
            start_local: local,
            start_global: parent.mul_transform(&local),
            parent,
            axes: [DVec3::X, DVec3::Y, DVec3::Z],
            others: Vec::new(),
        }
    }

    #[test]
    fn screen_world_round_trip_2d() {
        let proj = proj_2d(2.0);
        let p = DVec3::new(30.0, -12.5, 0.0);
        let Some(screen) = proj.to_screen(p) else {
            panic!("화면 밖");
        };
        let back = proj.to_world_2d(screen);
        assert!(
            (back.x - p.x).abs() < 1e-4 && (back.y - p.y).abs() < 1e-4,
            "{back}"
        );
    }

    #[test]
    fn move_along_x_follows_mouse_in_world_units() {
        let proj = proj_2d(2.0);
        let d = drag(GizmoMode::Move, Handle::Axis(0), GlobalTransform::IDENTITY);
        let t = drag_transform(&d, &proj, egui::pos2(440.0, 250.0), None);
        assert!((t.translation.x - 30.0).abs() < 1e-6, "{}", t.translation);
        assert!((t.translation.y - 20.0).abs() < 1e-6);
    }

    #[test]
    fn move_respects_rotated_scaled_parent() {
        let proj = proj_2d(1.0);
        let parent = GlobalTransform {
            translation: DVec3::ZERO,
            rotation: Quat::from_rotation_z(std::f32::consts::FRAC_PI_2),
            scale: Vec3::splat(2.0),
        };
        let d = drag(GizmoMode::Move, Handle::Center, parent);
        let t = drag_transform(&d, &proj, egui::pos2(410.0, 300.0), None);
        assert!((t.translation.x - 10.0).abs() < 1e-5, "{}", t.translation);
        assert!((t.translation.y - 15.0).abs() < 1e-5, "{}", t.translation);
    }

    #[test]
    fn rotate_2d_quarter_turn_counter_clockwise() {
        let proj = proj_2d(1.0);
        let d = drag(
            GizmoMode::Rotate,
            Handle::Axis(2),
            GlobalTransform::IDENTITY,
        );
        let Some(center) = proj.to_screen(d.start_global.translation) else {
            panic!("화면 밖");
        };
        let mut d = d;
        d.start_mouse = center + egui::vec2(50.0, 0.0);
        let t = drag_transform(&d, &proj, center + egui::vec2(0.0, -50.0), None);
        let x_axis = t.rotation * Vec3::X;
        assert!((x_axis - Vec3::Y).length() < 1e-4, "반시계 90°: {x_axis}");
    }

    #[test]
    fn scale_axis_and_snap() {
        let proj = proj_2d(1.0);
        let d = drag(GizmoMode::Scale, Handle::Axis(0), GlobalTransform::IDENTITY);
        let t = drag_transform(
            &d,
            &proj,
            egui::pos2(480.0, 300.0),
            Some(&crate::viewport::Snap::default()),
        );
        assert!((t.scale.x - 2.0).abs() < 1e-6, "{}", t.scale);
        assert!((t.scale.y - 1.0).abs() < 1e-6);
    }

    #[test]
    fn ray_through_center_hits_target_in_3d() {
        let camera = EditorCamera {
            mode: ViewMode::ThreeD,
            target: DVec3::new(1.0, 0.0, -2.0),
            ..EditorCamera::default()
        };
        let proj = Projection::new(&camera, egui::vec2(800.0, 600.0));
        let Some(center) = proj.to_screen(camera.target) else {
            panic!("목표가 화면 밖");
        };
        assert!(
            (center.x - 400.0).abs() < 0.01 && (center.y - 300.0).abs() < 0.01,
            "{center:?}"
        );
        let (origin, dir) = proj.ray(center);
        let to_target = (camera.target - origin).normalize();
        assert!(dir.dot(to_target) > 0.99999);
    }
}

mod prefabs {
    //! 프리팹 인스턴스 편집: 펼친 모양 읽기, 프리팹 안 엔티티 편집 = 덮어쓰기, 거부, 지우기·복제·풀기.

    use engine_reflect::{Value, ron};
    use engine_scene::SceneDoc;

    use crate::actions::{Action, apply_now, resolve_edit};
    use crate::doc::{EditOp, EditorDoc, History};
    use crate::schema::{EditorSchema, empty_schema};

    const SLIME: &str = r#"(
    format: 1,
    entities: {
        "slime": (components: {"Health": (current: 30.0, max: 30.0), "Name": ("Slime")}),
        "slime/eye": (parent: "slime", components: {"Look": (tint: 0.7)}),
    },
)
"#;

    const LEVEL: &str = r#"(
    format: 1,
    entities: {
        "a": (
            prefab: (
                source: (path: "prefabs/slime.prefab.ron"),
            ),
            components: {
                "Name": ("Slime A"),
            },
        ),
        "a/hat": (
            parent: "a/eye",
            components: {"Name": ("Hat")},
        ),
        "rock": (
            components: {"Name": ("Rock")},
        ),
    },
)
"#;

    fn schema() -> EditorSchema {
        let mut schema = empty_schema();
        schema.components.insert(
            "Health".into(),
            engine_scene::schema::ComponentSchema {
                type_key: "Health".into(),
                default: "(current: 100.0, max: 100.0)".into(),
            },
        );
        EditorSchema::new(schema, "test")
    }

    fn doc() -> EditorDoc {
        let scene = match SceneDoc::parse(LEVEL) {
            Ok(s) => s,
            Err(e) => panic!("{e}"),
        };
        let mut doc = EditorDoc {
            source: Some((LEVEL.to_owned(), scene.clone())),
            scene,
            ..EditorDoc::default()
        };
        doc.prefab_texts
            .insert("prefabs/slime.prefab.ron".into(), SLIME.into());
        doc.rebuild_view();
        assert_eq!(doc.view_error, None);
        doc
    }

    fn value(text: &str) -> Value {
        match ron::from_str(text) {
            Ok(v) => v,
            Err(e) => panic!("{text}: {e}"),
        }
    }

    #[test]
    fn view_shows_prefab_parts_with_overrides() {
        let doc = doc();
        assert_eq!(doc.children("a"), ["a/eye"]);
        assert_eq!(doc.children("a/eye"), ["a/hat"]);
        assert!(doc.is_part("a/eye") && !doc.is_part("a") && !doc.is_part("rock"));
        assert!(doc.is_overridden("a", "Name") && !doc.is_overridden("a", "Health"));
        let name = doc.component("a", "Name").map(ron::to_string);
        assert_eq!(name.as_deref(), Some("(\"Slime A\")"));
    }

    #[test]
    fn editing_a_part_writes_only_changed_fields_as_override() {
        let mut doc = doc();
        let mut history = History::default();
        let schema = schema();
        let op = EditOp::SetComponent {
            key: "a".into(),
            name: "Health".into(),
            value: Some(schema.stored("Health", &value("(current: 5.0, max: 30.0)"))),
        };
        let resolved = match resolve_edit(&doc, &schema, op) {
            Ok(op) => op,
            Err(e) => panic!("{e}"),
        };
        assert!(history.apply(&mut doc, "체력", resolved).is_ok());
        let root = doc.raw_entity("a").map(|e| e.components.clone());
        let health = root
            .as_ref()
            .and_then(|c| c.iter().find(|(n, _)| n == "Health"))
            .map(|(_, v)| ron::to_string(v));
        assert_eq!(health.as_deref(), Some("(current: 5.0)"), "바뀐 필드만");
        let look = |tint: &str| EditOp::SetComponent {
            key: "a/eye".into(),
            name: "Look".into(),
            value: Some(value(&format!("(tint: {tint})"))),
        };
        for (tint, expected) in [("0.2", true), ("0.7", false)] {
            let op = match resolve_edit(&doc, &schema, look(tint)) {
                Ok(op) => op,
                Err(e) => panic!("{e}"),
            };
            assert!(history.apply(&mut doc, "눈", op).is_ok());
            let has = doc
                .raw_entity("a")
                .and_then(|e| e.prefab.as_ref())
                .is_some_and(|p| p.override_of("eye").is_some());
            assert_eq!(has, expected, "tint {tint}");
        }
        assert_eq!(
            doc.component("a/eye", "Look")
                .map(ron::to_string)
                .as_deref(),
            Some("(tint: 0.7)")
        );
        let text = doc.to_text();
        assert!(text.contains("\"Health\": (current: 5.0)"), "{text}");
        while history.undo(&mut doc).is_some() {}
        assert!(!doc.dirty(), "Undo를 다 하면 원래대로");
    }

    #[test]
    fn parts_cannot_be_moved_or_deleted_but_instances_can() {
        let mut doc = doc();
        let schema = schema();
        let refuse = EditOp::SetParent {
            key: "a/eye".into(),
            parent: Some("rock".into()),
        };
        assert!(resolve_edit(&doc, &schema, refuse).is_err());
        let under = EditOp::SetParent {
            key: "rock".into(),
            parent: Some("a/eye".into()),
        };
        assert!(doc.apply(under).is_ok());
        let op = doc.remove_subtree("a");
        assert!(doc.apply(op).is_ok(), "{:?}", doc.scene);
        assert!(doc.scene.entities.is_empty(), "{:?}", doc.scene);
    }

    #[test]
    fn duplicate_instance_remaps_children_of_parts() {
        let mut doc = doc();
        let Some((op, copy)) = doc.duplicate_subtree("a") else {
            panic!("복제 연산 없음");
        };
        assert!(doc.apply(op).is_ok());
        assert_eq!(copy, "a_2");
        assert_eq!(doc.children("a_2/eye"), ["a/hat_2"]);
        assert!(doc.raw_entity("a_2").is_some_and(|e| e.prefab.is_some()));
    }

    #[test]
    fn unpack_flattens_with_overrides() {
        let mut world = engine_ecs::World::new();
        world.insert_resource(doc());
        world.insert_resource(History::default());
        world.insert_resource(crate::EditorState::default());
        world.insert_resource(crate::actions::PendingActions::default());
        apply_now(&mut world, Action::UnpackPrefab { key: "a".into() });
        let Some(doc) = world.resource::<EditorDoc>() else {
            panic!("문서 없음");
        };
        assert!(!doc.scene.has_prefabs(), "{:?}", doc.scene);
        let keys: Vec<&str> = doc.scene.entities.iter().map(|e| e.key.as_str()).collect();
        assert_eq!(keys, ["a", "a/eye", "a/hat", "rock"]);
        assert_eq!(
            doc.component("a", "Name").map(ron::to_string).as_deref(),
            Some("(\"Slime A\")")
        );
    }

    const SLIME_FILE: &str = r#"(
    format: 1,
    entities: {
        "slime": (
            components: {
                "Health": (current: 30.0, max: 30.0),
                "Name": ("Slime"),
            },
        ),
        // 눈은 손으로 맞춘 줄
        "slime/eye": (
            parent: "slime",
            components: {"Look": (tint: 0.7)},
        ),
    },
)
"#;

    const TWO: &str = r#"(
    format: 1,
    entities: {
        "a": (
            prefab: (
                source: (path: "prefabs/slime.prefab.ron"),
            ),
            components: {
                "Health": (current: 10.0),
            },
        ),
        "b": (
            prefab: (
                source: (path: "prefabs/slime.prefab.ron"),
            ),
            components: {},
        ),
    },
)
"#;

    #[test]
    fn apply_writes_override_into_prefab_file() {
        let assets = std::env::temp_dir().join(format!("rustengine-apply-{}", std::process::id()));
        let scene = match SceneDoc::parse(TWO) {
            Ok(s) => s,
            Err(e) => panic!("{e}"),
        };
        let mut doc = EditorDoc {
            source: Some((TWO.to_owned(), scene.clone())),
            scene,
            ..EditorDoc::default()
        };
        doc.prefab_texts
            .insert("prefabs/slime.prefab.ron".into(), SLIME_FILE.into());
        doc.rebuild_view();
        let mut world = engine_ecs::World::new();
        world.insert_resource(doc);
        world.insert_resource(History::default());
        world.insert_resource(crate::EditorState::default());
        world.insert_resource(crate::actions::PendingActions::default());
        world.insert_resource(crate::Project {
            root: assets.clone(),
            assets: assets.clone(),
            cargo: None,
            game: None,
            schema: None,
            refresh_schema: crate::project::SchemaRefresh::Never,
        });
        apply_now(
            &mut world,
            Action::ApplyOverride {
                key: "a".into(),
                component: Some("Health".into()),
            },
        );
        let written = engine_platform::fs::read_text(&assets.join("prefabs/slime.prefab.ron"))
            .unwrap_or_default();
        let _ = std::fs::remove_dir_all(&assets);
        let expected =
            SLIME_FILE.replace("(current: 30.0, max: 30.0)", "(current: 10.0, max: 30.0)");
        assert_eq!(
            written, expected,
            "바꾼 블록만 다시 쓰고 주석·손으로 맞춘 줄은 그대로"
        );
        let Some(doc) = world.resource::<EditorDoc>() else {
            panic!("문서 없음");
        };
        assert!(!doc.is_overridden("a", "Health"), "덮어쓰기는 지워짐");
        assert_eq!(
            doc.component("b", "Health").map(ron::to_string).as_deref(),
            Some("(current: 10.0, max: 30.0)"),
            "다른 인스턴스도 따라온다"
        );
    }
}

fn multi_world(extra: &[(&str, String)]) -> engine_ecs::World {
    let mut world = engine_ecs::World::new();
    world.insert_resource(doc());
    world.insert_resource(History::default());
    world.insert_resource(crate::EditorState::default());
    world.insert_resource(crate::actions::PendingActions::default());
    let mut schema = empty_schema();
    schema.components.insert(
        "Health".into(),
        engine_scene::schema::ComponentSchema {
            type_key: "Health".into(),
            default: "(current: 100.0, max: 100.0)".into(),
        },
    );
    for (name, default) in extra {
        schema.components.insert(
            (*name).into(),
            engine_scene::schema::ComponentSchema {
                type_key: (*name).into(),
                default: default.clone(),
            },
        );
    }
    world.insert_resource(EditorSchema::new(schema, "test"));
    world
}

mod multi {
    //! 다중 선택: Ctrl·Shift 선택, 한 번에 지우기·복제(Undo 한 칸), 다중 편집(바꾼 필드만), 함께 움직이기.

    use engine_ecs::World;
    use engine_reflect::ron;
    use engine_transform::{Quat, Transform};

    use crate::actions::{Action, apply_now};
    use crate::doc::EditorDoc;

    fn world() -> World {
        super::multi_world(&[])
    }

    fn selection(world: &World) -> Vec<String> {
        world
            .resource::<crate::EditorState>()
            .map_or_default(crate::EditorState::selection)
    }

    fn keys(world: &World) -> Vec<String> {
        world
            .resource::<EditorDoc>()
            .map_or_default(|d| d.scene.entities.iter().map(|e| e.key.clone()).collect())
    }

    #[test]
    fn toggle_and_range_select() {
        let mut world = world();
        apply_now(&mut world, Action::Select(Some("slime".into())));
        apply_now(&mut world, Action::ToggleSelect("player".into()));
        assert_eq!(selection(&world), ["slime", "player"]);
        apply_now(&mut world, Action::ToggleSelect("slime".into()));
        assert_eq!(
            selection(&world),
            ["player"],
            "주 선택을 빼면 다음 것이 주 선택"
        );
        apply_now(&mut world, Action::SelectRange("slime".into()));
        assert_eq!(selection(&world), ["player", "player/sword", "slime"]);
        apply_now(&mut world, Action::Select(Some("slime".into())));
        assert_eq!(
            selection(&world),
            ["slime"],
            "보통 클릭은 함께 선택을 지운다"
        );
    }

    #[test]
    fn delete_and_duplicate_many_are_one_undo_each() {
        let mut world = world();
        let original = keys(&world);
        apply_now(
            &mut world,
            Action::SelectMany(vec!["player".into(), "player/sword".into(), "slime".into()]),
        );
        apply_now(&mut world, Action::DuplicateSelected);
        assert_eq!(keys(&world).len(), 6, "{:?}", keys(&world));
        let copies = selection(&world);
        assert_eq!(copies.len(), 2, "자식은 부모와 함께 복제: {copies:?}");
        assert!(copies.iter().all(|k| !original.contains(k)));
        apply_now(&mut world, Action::Undo);
        assert_eq!(keys(&world), original, "복제는 Undo 한 번");

        apply_now(
            &mut world,
            Action::SelectMany(vec!["player/sword".into(), "slime".into()]),
        );
        apply_now(&mut world, Action::DeleteSelected);
        assert_eq!(keys(&world), ["player"]);
        assert_eq!(selection(&world), Vec::<String>::new());
        apply_now(&mut world, Action::Undo);
        assert_eq!(keys(&world), original, "지우기도 Undo 한 번");
    }

    #[test]
    fn edit_all_applies_only_changed_fields() {
        let mut world = world();
        for (key, value) in [("player", "(current: 10.0)"), ("slime", "(current: 70.0)")] {
            apply_now(
                &mut world,
                Action::Edit {
                    label: "준비".into(),
                    op: crate::doc::EditOp::SetComponent {
                        key: key.into(),
                        name: "Health".into(),
                        value: Some(super::value(value)),
                    },
                    gesture: None,
                },
            );
        }
        apply_now(
            &mut world,
            Action::SelectMany(vec!["player".into(), "slime".into(), "player/sword".into()]),
        );
        apply_now(
            &mut world,
            Action::EditAll {
                label: "체력".into(),
                key: "player".into(),
                name: "Health".into(),
                value: super::value("(current: 10.0, max: 250.0)"),
                gesture: None,
            },
        );
        let health = |world: &World, key: &str| {
            world
                .resource::<EditorDoc>()
                .and_then(|d| d.component(key, "Health").map(ron::to_string))
        };
        assert_eq!(
            health(&world, "player").as_deref(),
            Some("(current: 10.0, max: 250.0)")
        );
        assert_eq!(
            health(&world, "slime").as_deref(),
            Some("(current: 70.0, max: 250.0)")
        );
        assert_eq!(
            health(&world, "player/sword"),
            None,
            "그 컴포넌트가 없는 선택은 건드리지 않는다"
        );
        apply_now(&mut world, Action::Undo);
        assert_eq!(
            health(&world, "slime").as_deref(),
            Some("(current: 70.0)"),
            "Undo 한 번"
        );
    }

    #[test]
    fn others_follow_the_primary_gizmo_delta() {
        let from = Transform::from_xyz(10.0, 0.0, 0.0);
        let to = Transform {
            translation: engine_transform::DVec3::new(15.0, 2.0, 0.0),
            rotation: Quat::from_rotation_z(0.5),
            scale: engine_transform::Vec3::splat(2.0),
        };
        let start = Transform::from_xyz(-3.0, 4.0, 1.0);
        let moved = crate::viewport::follow(&from, &to, &start);
        assert_eq!(
            moved.translation,
            engine_transform::DVec3::new(2.0, 6.0, 1.0)
        );
        assert!(moved.rotation.angle_between(Quat::from_rotation_z(0.5)) < 1e-5);
        assert_eq!(moved.scale, engine_transform::Vec3::splat(2.0));
    }
}

mod tiles {
    use engine::tilemap::Tilemap;
    use engine_ecs::World;
    use engine_reflect::{Reflect, ron};

    use crate::actions::{Action, apply_now};
    use crate::doc::{EditOp, EditorDoc};
    use crate::schema::EditorSchema;

    fn world() -> World {
        let default = ron::to_string(&Tilemap::default().to_value());
        let mut world = super::multi_world(&[("Tilemap", default)]);
        apply_now(
            &mut world,
            Action::Edit {
                label: "타일맵".into(),
                op: EditOp::SetComponent {
                    key: "slime".into(),
                    name: "Tilemap".into(),
                    value: Some(super::value(
                        r##"(legend: [(symbol: "#", frame: 0)], layers: [(name: "g", rows: [".."])])"##,
                    )),
                },
                gesture: None,
            },
        );
        world
    }

    fn rows(world: &World) -> Vec<String> {
        let (Some(doc), Some(schema)) = (
            world.resource::<EditorDoc>(),
            world.resource::<EditorSchema>(),
        ) else {
            return Vec::new();
        };
        doc.component("slime", "Tilemap")
            .and_then(|v| Tilemap::from_value(&schema.filled("Tilemap", v)).ok())
            .map_or_else(Vec::new, |m| m.layers[0].rows.clone())
    }

    fn paint(world: &mut World, cells: Vec<(usize, usize)>, symbol: char) {
        apply_now(
            world,
            Action::PaintTiles {
                key: "slime".into(),
                layer: 0,
                cells,
                symbol,
                gesture: Some("stroke".into()),
            },
        );
    }

    #[test]
    fn brush_stroke_edits_rows_and_undoes_in_one_step() {
        let mut world = world();
        paint(&mut world, vec![(1, 0), (2, 1)], '#');
        paint(&mut world, vec![(0, 0)], '#');
        apply_now(&mut world, Action::EndGesture);
        assert_eq!(rows(&world), ["##", "..#"]);
        paint(&mut world, vec![(9, 9)], '?');
        assert_eq!(rows(&world), ["##", "..#"], "범례에 없는 글자는 거부");
        apply_now(&mut world, Action::Undo);
        assert_eq!(rows(&world), [".."]);
    }
}

mod tools {
    //! 키 바꾸기, 복사·붙여넣기, 한 번에 부모 바꾸기, 구문 조각, 외부 편집기 명령.

    use engine_ecs::World;

    use crate::actions::{Action, apply_now};
    use crate::code::{Language, Token, tokenize};
    use crate::doc::EditorDoc;

    fn keys(world: &World) -> Vec<String> {
        world
            .resource::<EditorDoc>()
            .map_or_default(|d| d.scene.entities.iter().map(|e| e.key.clone()).collect())
    }

    fn parent(world: &World, key: &str) -> Option<String> {
        world
            .resource::<EditorDoc>()
            .and_then(|d| d.entity(key).and_then(|e| e.parent.clone()))
    }

    fn selection(world: &World) -> Vec<String> {
        world
            .resource::<crate::EditorState>()
            .map_or_default(crate::EditorState::selection)
    }

    #[test]
    fn rename_moves_children_and_selection_and_undoes() {
        let mut world = super::multi_world(&[]);
        apply_now(&mut world, Action::Select(Some("player".into())));
        apply_now(
            &mut world,
            Action::Rename {
                key: "player".into(),
                to: "hero".into(),
            },
        );
        assert_eq!(keys(&world), ["hero", "player/sword", "slime"]);
        assert_eq!(parent(&world, "player/sword").as_deref(), Some("hero"));
        assert_eq!(selection(&world), ["hero"]);
        apply_now(
            &mut world,
            Action::Rename {
                key: "hero".into(),
                to: "slime".into(),
            },
        );
        assert_eq!(keys(&world)[0], "hero", "이미 있는 키로는 바꾸지 않는다");
        apply_now(&mut world, Action::Undo);
        assert_eq!(keys(&world), ["player", "player/sword", "slime"]);
        assert_eq!(parent(&world, "player/sword").as_deref(), Some("player"));
    }

    #[test]
    fn paste_inserts_subtree_with_new_keys_in_one_undo() {
        let mut world = super::multi_world(&[]);
        let original = keys(&world);
        apply_now(&mut world, Action::Select(Some("player".into())));
        apply_now(&mut world, Action::Copy);
        apply_now(&mut world, Action::Paste);
        let now = keys(&world);
        assert_eq!(now.len(), 5, "{now:?}");
        let pasted = selection(&world);
        assert_eq!(pasted.len(), 1, "붙여넣은 루트만 고른다: {pasted:?}");
        assert!(!original.contains(&pasted[0]));
        let child = now
            .iter()
            .find(|k| !original.contains(k) && **k != pasted[0]);
        assert_eq!(
            child.and_then(|c| parent(&world, c)),
            Some(pasted[0].clone()),
            "자식은 붙여넣은 부모를 따라간다"
        );
        apply_now(&mut world, Action::Undo);
        assert_eq!(keys(&world), original, "붙여넣기는 Undo 한 번");

        apply_now(&mut world, Action::Select(Some("slime".into())));
        apply_now(&mut world, Action::Cut);
        assert_eq!(keys(&world), ["player", "player/sword"]);
        apply_now(&mut world, Action::Paste);
        assert_eq!(keys(&world), ["player", "player/sword", "slime"]);
    }

    #[test]
    fn reparent_many_is_one_undo() {
        let mut world = super::multi_world(&[]);
        apply_now(
            &mut world,
            Action::Reparent {
                keys: vec!["player/sword".into(), "slime".into()],
                parent: None,
            },
        );
        assert_eq!(parent(&world, "player/sword"), None);
        apply_now(
            &mut world,
            Action::Reparent {
                keys: vec!["player/sword".into(), "slime".into()],
                parent: Some("player".into()),
            },
        );
        assert_eq!(parent(&world, "slime").as_deref(), Some("player"));
        apply_now(&mut world, Action::Undo);
        assert_eq!(parent(&world, "slime"), None);
        assert_eq!(parent(&world, "player/sword"), None);
    }

    #[test]
    fn tokens_cover_the_text_and_classify_luau() {
        let text = "local x = 12 -- 수\nprint(\"안녕\") --[[ 여러\n줄 ]] return";
        let tokens = tokenize(text, Language::Luau);
        assert_eq!(tokens.iter().map(|(n, _)| n).sum::<usize>(), text.len());
        let mut at = 0;
        let mut seen = Vec::new();
        for (len, token) in tokens {
            if token != Token::Text {
                seen.push((&text[at..at + len], token));
            }
            at += len;
        }
        assert_eq!(
            seen,
            [
                ("local", Token::Keyword),
                ("12", Token::Number),
                ("-- 수", Token::Comment),
                ("\"안녕\"", Token::String),
                ("--[[ 여러\n줄 ]]", Token::Comment),
                ("return", Token::Keyword),
            ]
        );
    }

    #[test]
    fn external_editor_template_fills_file_and_line() {
        let args = crate::external::editor_args(
            "code -g {file}:{line}",
            std::path::Path::new("src/lib.rs"),
            12,
        );
        assert_eq!(args, ["code", "-g", "src/lib.rs:12"]);
    }
}

#[test]
fn luau_syntax_error_reports_its_line() {
    let text = "local M = {}\nfunction M.on_update(self, dt\nreturn M\n";
    let error = engine_script::types::compile_check("scripts/spin.luau", text)
        .err()
        .map(|e| crate::code::parse_error(&e.to_string()));
    assert_eq!(error.map(|(line, _)| line), Some(3));
}
