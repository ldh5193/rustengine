use std::path::{Path, PathBuf};

use crate::{
    AssetId, AssetIndex, AssetRef, AssetServer, Assets, Image, LoadMode, LoadState, MetaFile,
    meta_path,
};

fn temp_root(name: &str) -> PathBuf {
    let root = std::env::temp_dir()
        .join(format!("rustengine-asset-{name}-{}", std::process::id()))
        .join("assets");
    let _ = engine_platform::fs::list_files(&root); // 없으면 무시
    root
}

/// 2x1 PNG.
fn write_png(path: &Path, color: [u8; 4]) {
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, 2, 1);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer
            .write_image_data(&[color[0], color[1], color[2], color[3], 0, 0, 255, 255])
            .unwrap();
    }
    engine_platform::fs::write_output_file(path, &bytes).unwrap();
}

#[test]
fn scan_creates_meta_and_rename_keeps_uid() {
    let root = temp_root("rename");
    let ship = root.join("images/ship.png");
    write_png(&ship, [255, 0, 0, 255]);
    let index = AssetIndex::scan(&root, true).unwrap();
    assert_eq!(index.created, ["images/ship.png.meta"]);
    let uid = index.by_path("images/ship.png").unwrap().uid.clone();

    let saved = AssetRef {
        uid: Some(uid.clone()),
        path: "images/ship.png".into(),
    };

    let renamed = root.join("images/player_ship.png");
    engine_platform::fs::move_file(&ship, &renamed).unwrap();
    engine_platform::fs::move_file(&meta_path(&ship), &meta_path(&renamed)).unwrap();

    let mut server = AssetServer::new(root.clone(), LoadMode::Sync, false);
    assert!(server.index().created.is_empty(), "UID는 .meta를 따라간다");
    let id = server.resolve(&saved).expect("UID로 찾는다");
    assert_eq!(id, AssetId::from_uid(&uid));
    assert_eq!(
        server.index().by_uid(&uid).unwrap().path,
        "images/player_ship.png"
    );

    let mut images = Assets::<Image>::default();
    server.request(id, &mut images);
    assert_eq!(server.state(id), Some(&LoadState::Loaded));
    let image = images.get(id).unwrap();
    assert_eq!(
        (image.width, image.height, &image.rgba[..4]),
        (2, 1, &[255, 0, 0, 255][..])
    );
}

#[test]
fn path_fallback_cache_and_reload() {
    let root = temp_root("cache");
    let coin = root.join("coin.png");
    write_png(&coin, [255, 255, 0, 255]);
    let mut server = AssetServer::new(root.clone(), LoadMode::Sync, false);
    let id = server
        .resolve(&AssetRef::path("coin.png"))
        .expect("경로로 찾는다");
    assert!(server.resolve(&AssetRef::path("nope.png")).is_none());

    let mut images = Assets::<Image>::default();
    server.request(id, &mut images);
    assert_eq!(images.get(id).unwrap().version, 1);
    let uid = server.index().by_path("coin.png").unwrap().uid.clone();
    let cache = root
        .parent()
        .unwrap()
        .join(format!(".cache/imported/{uid}.rgba"));
    assert!(engine_platform::fs::exists(&cache), "임포트 캐시를 쓴다");

    write_png(&coin, [0, 255, 0, 255]); // 파일이 바뀜
    server.reload(id, &mut images);
    let image = images.get(id).unwrap();
    assert_eq!(
        (image.version, &image.rgba[..4]),
        (2, &[0, 255, 0, 255][..]),
        "다시 불러온 내용"
    );
}

#[test]
fn asset_ref_reads_old_string_form_and_new_struct_form() {
    use engine_reflect::{Reflect, ron};
    let old = AssetRef::from_value(&ron::from_str("\"images/ship.png\"").unwrap()).unwrap();
    assert_eq!(old, AssetRef::path("images/ship.png"));
    let new =
        AssetRef::from_value(&ron::from_str("(uid: \"img_1\", path: \"a.png\")").unwrap()).unwrap();
    assert_eq!(new.uid.as_deref(), Some("img_1"));
    assert_eq!(
        ron::to_string(&new.to_value()),
        "(uid: \"img_1\", path: \"a.png\")"
    );
}

#[derive(engine_ecs::Component, engine_reflect::Reflect, Debug, Clone, PartialEq, Default)]
struct Clip {
    /// 에셋
    asset: AssetRef,
    /// 크기
    volume: f32,
}

#[test]
fn scene_keeps_uid_of_asset_ref_with_none_default() {
    use engine_ecs::{Entity, World};
    use engine_scene::{TypeRegistry, load_scene, save_scene};

    let mut world = World::new();
    let mut registry = TypeRegistry::new();
    registry.register::<Clip>();
    world.insert_resource(registry);
    let text = r#"(
    format: 1,
    entities: {
        "lamp": (
            components: {
                "Clip": (asset: (uid: "mdl_00000001", path: "models/lantern.gltf")),
            },
        ),
        "hum": (
            components: {
                "Clip": (asset: (path: "audio/hum.wav"), volume: 0.5),
            },
        ),
    },
)
"#;
    let report = load_scene(&mut world, text).unwrap();
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    let mut clips: Vec<Clip> = world
        .query::<(Entity, &Clip)>()
        .map(|(_, c)| c.clone())
        .collect();
    clips.sort_by(|a, b| a.asset.path.cmp(&b.asset.path));
    assert_eq!(clips[0].asset, AssetRef::path("audio/hum.wav"));
    assert_eq!(
        clips[1].asset.uid.as_deref(),
        Some("mdl_00000001"),
        "uid 유지"
    );

    let saved = save_scene(&world).unwrap();
    assert!(saved.contains("uid: \"mdl_00000001\""), "{saved}");
    assert!(
        !saved.contains("uid: None") && !saved.contains("uid: \"\""),
        "없는 uid는 기본값이라 생략: {saved}"
    );

    let mut again = World::new();
    let mut registry = TypeRegistry::new();
    registry.register::<Clip>();
    again.insert_resource(registry);
    load_scene(&mut again, &saved).unwrap();
    assert_eq!(save_scene(&again).unwrap(), saved);
}

#[test]
fn duplicate_uid_fixed_by_deleting_uid_gets_new_uid() {
    let root = temp_root("dupuid");
    let a = root.join("a.png");
    let b = root.join("b.png");
    write_png(&a, [1, 2, 3, 255]);
    write_png(&b, [1, 2, 3, 255]);
    let meta = "(format: 1, uid: \"img_0000dead\", importer: \"image\", settings: (srgb: false, filter: Linear))";
    engine_platform::fs::write_output_file(&meta_path(&a), meta.as_bytes()).unwrap();
    engine_platform::fs::write_output_file(&meta_path(&b), meta.as_bytes()).unwrap();
    let index = AssetIndex::scan(&root, true).unwrap();
    assert!(index.issues.iter().any(|i| i.message.contains("겹칩니다")));

    let no_uid = "(format: 1, importer: \"image\", settings: (srgb: false, filter: Linear))";
    engine_platform::fs::write_output_file(&meta_path(&b), no_uid.as_bytes()).unwrap();

    let check = AssetIndex::scan(&root, false).unwrap();
    assert!(check.by_path("b.png").is_none());
    assert!(
        check
            .issues
            .iter()
            .any(|i| i.message.contains("uid가 없습니다"))
    );

    let index = AssetIndex::scan(&root, true).unwrap();
    assert!(index.issues.is_empty(), "{:?}", index.issues);
    assert_eq!(index.created, ["b.png.meta"]);
    let entry = index.by_path("b.png").unwrap();
    assert_ne!(entry.uid, "img_0000dead");
    assert!(!entry.settings.srgb, "설정은 유지");
    let rewritten =
        MetaFile::parse(&engine_platform::fs::read_text(&meta_path(&b)).unwrap()).unwrap();
    assert_eq!(rewritten.uid, entry.uid, "파일에 새 uid를 쓴다");
}

#[test]
fn reload_of_non_image_goes_to_changed() {
    let root = temp_root("reload-script");
    engine_platform::fs::write_output_file(&root.join("scripts/a.luau"), b"return {}").unwrap();
    write_png(&root.join("b.png"), [9, 9, 9, 255]);
    let mut server = AssetServer::new(root, LoadMode::Sync, false);
    let mut images = Assets::<Image>::default();

    let script = server.resolve(&AssetRef::path("scripts/a.luau")).unwrap();
    server.reload(script, &mut images);
    assert_eq!(server.state(script), None, "PNG로 임포트하지 않는다");
    server.reload(script, &mut images);
    assert_eq!(server.take_changed("script"), [script], "한 번만 들어간다");

    let image = server.resolve(&AssetRef::path("b.png")).unwrap();
    server.reload(image, &mut images);
    assert_eq!(server.state(image), Some(&LoadState::Loaded));
    assert_eq!(server.take_changed("image"), Vec::<AssetId>::new());
}
