use std::path::{Path, PathBuf};

use crate::{
    AssetId, AssetIndex, AssetRef, AssetServer, Assets, Image, LoadMode, LoadState, MetaFile,
    meta_path,
};

/// 테스트마다 따로 쓰는 임시 에셋 폴더.
fn temp_root(name: &str) -> PathBuf {
    let root = std::env::temp_dir()
        .join(format!("rustengine-asset-{name}-{}", std::process::id()))
        .join("assets");
    let _ = engine_platform::fs::list_files(&root); // 없으면 무시
    root
}

/// 2x1 PNG (왼쪽 빨강, 오른쪽 파랑).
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

    // 원래 경로로 저장된 참조
    let saved = AssetRef {
        uid: Some(uid.clone()),
        path: "images/ship.png".into(),
    };

    // 파일 탐색기에서 이름 바꾸기 (.meta도 같이)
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
    let meta = MetaFile::new_image("x");
    assert!(MetaFile::parse(&meta.to_text()).is_ok());
}
