//! 에셋 브라우저: 폴더 목록, 이미지 썸네일, 뷰포트로 끌어 놓기, 씬 더블클릭 = 열기.

use std::collections::{BTreeSet, HashMap};

use engine_asset::{AssetRef, AssetServer, Assets, Image};
use engine_ecs::World;
use engine_ui::egui;

use crate::EditorState;
use crate::actions::Action;

/// 끌고 다니는 에셋.
#[derive(Debug, Clone)]
pub struct AssetPayload {
    /// 에셋 폴더 기준 경로.
    pub path: String,
    /// 에셋 UID (씬 참조에 적는다).
    pub uid: String,
    /// 임포터.
    pub importer: String,
}

/// 이미지 썸네일 텍스처 캐시 (에셋 ID → (이미지 버전, 텍스처)).
#[derive(Default)]
pub struct Thumbnails(HashMap<u64, (u32, egui::TextureHandle)>);

impl std::fmt::Debug for Thumbnails {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Thumbnails({})", self.0.len())
    }
}

struct Item {
    path: String,
    uid: String,
    importer: String,
    name: String,
}

fn folder_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

fn icon(importer: &str) -> &'static str {
    match importer {
        "image" => "[이미지]",
        "gltf" => "[glTF]",
        "script" => "[스크립트]",
        "audio" => "[소리]",
        "graph" => "[그래프]",
        "scene" => "[씬]",
        "prefab" => "[프리팹]",
        "sheet" => "[시트]",
        "particle" => "[파티클]",
        _ => "[파일]",
    }
}

fn thumbnail(
    world: &mut World,
    ctx: &egui::Context,
    uid: &str,
    path: &str,
) -> Option<egui::TextureHandle> {
    let reference = AssetRef {
        uid: Some(uid.to_owned()),
        path: path.to_owned(),
    };
    let id = world.resource_mut::<AssetServer>()?.resolve(&reference)?;
    let mut images = world.remove_resource::<Assets<Image>>()?;
    if let Some(server) = world.resource_mut::<AssetServer>() {
        server.request(id, &mut images);
    }
    let result = images.get(id).and_then(|image| {
        let cached = world
            .resource::<Thumbnails>()
            .and_then(|t| t.0.get(&id.0))
            .filter(|(v, _)| *v == image.version)
            .map(|(_, h)| h.clone());
        if cached.is_some() {
            return cached;
        }
        let size = [
            usize::try_from(image.width).ok()?,
            usize::try_from(image.height).ok()?,
        ];
        let color = egui::ColorImage::from_rgba_unmultiplied(size, &image.rgba);
        let handle = ctx.load_texture(format!("thumb-{uid}"), color, egui::TextureOptions::NEAREST);
        let version = image.version;
        if let Some(t) = world.resource_mut::<Thumbnails>() {
            t.0.insert(id.0, (version, handle.clone()));
        }
        Some(handle)
    });
    world.insert_resource(images);
    result
}

/// 에셋 브라우저를 그린다.
#[expect(clippy::too_many_lines, reason = "폴더 목록과 항목 격자를 한 패널에")]
pub fn show(
    ui: &mut egui::Ui,
    world: &mut World,
    state: &mut EditorState,
    actions: &mut Vec<Action>,
) {
    let mut items: Vec<Item> = world.resource::<AssetServer>().map_or_default(|s| {
        s.index()
            .iter()
            .map(|e| Item {
                path: e.path.clone(),
                uid: e.uid.clone(),
                importer: e.importer.clone(),
                name: e.path.rsplit('/').next().unwrap_or(&e.path).to_owned(),
            })
            .collect()
    });
    for scene in &state.scenes {
        items.push(Item {
            path: scene.clone(),
            uid: String::new(),
            importer: "scene".to_owned(),
            name: scene.rsplit('/').next().unwrap_or(scene).to_owned(),
        });
    }
    items.sort_by(|a, b| a.path.cmp(&b.path));
    let mut folders: BTreeSet<String> = BTreeSet::new();
    for item in &items {
        let mut dir = folder_of(&item.path);
        loop {
            folders.insert(dir.to_owned());
            match dir.rsplit_once('/') {
                Some((parent, _)) => dir = parent,
                None if !dir.is_empty() => dir = "",
                None => break,
            }
        }
    }
    let ctx = ui.ctx().clone();
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.set_width(160.0);
            egui::ScrollArea::vertical()
                .id_salt("asset_folders")
                .show(ui, |ui| {
                    for folder in &folders {
                        let depth = if folder.is_empty() {
                            0
                        } else {
                            folder.matches('/').count() + 1
                        };
                        let label = if folder.is_empty() {
                            "assets".to_owned()
                        } else {
                            folder.rsplit('/').next().unwrap_or(folder).to_owned()
                        };
                        ui.horizontal(|ui| {
                            #[expect(clippy::cast_precision_loss, reason = "들여쓰기")]
                            ui.add_space(depth as f32 * 10.0);
                            if ui
                                .selectable_label(state.folder == *folder, label.clone())
                                .clicked()
                            {
                                state.folder.clone_from(folder);
                            }
                        });
                    }
                });
        });
        ui.separator();
        egui::ScrollArea::vertical()
            .id_salt("asset_items")
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for item in items.iter().filter(|i| folder_of(&i.path) == state.folder) {
                        let payload = AssetPayload {
                            path: item.path.clone(),
                            uid: item.uid.clone(),
                            importer: item.importer.clone(),
                        };
                        let texture = (item.importer == "image")
                            .then(|| thumbnail(world, &ctx, &item.uid, &item.path))
                            .flatten();
                        let id = ui.scope_id().with(("asset", &item.path));
                        let response = ui
                            .dnd_drag_source(id, payload, |ui| {
                                ui.vertical(|ui| {
                                    ui.set_width(72.0);
                                    match &texture {
                                        Some(t) => {
                                            ui.add(
                                                egui::Image::new(t)
                                                    .fit_to_exact_size(egui::vec2(48.0, 48.0)),
                                            );
                                        }
                                        None => {
                                            ui.label(
                                                egui::RichText::new(icon(&item.importer))
                                                    .size(13.0),
                                            );
                                        }
                                    }
                                    ui.add(
                                        egui::Label::new(egui::RichText::new(&item.name).small())
                                            .truncate(),
                                    );
                                })
                            })
                            .response
                            .on_hover_text(format!(
                                "{}\n{} {}",
                                item.path, item.importer, item.uid
                            ));
                        if response.double_clicked()
                            && (item.importer == "scene" || item.importer == "prefab")
                        {
                            actions.push(Action::Open(item.path.clone().into()));
                        } else if response.double_clicked()
                            && matches!(item.importer.as_str(), "particle" | "sheet" | "image")
                        {
                            actions.push(Action::PreviewAsset(item.path.clone(), None));
                        }
                    }
                });
            });
    });
}

/// 테스트·명령용: 경로 → (UID, 임포터).
#[must_use]
pub fn lookup(world: &World, path: &str) -> Option<(String, String)> {
    let server = world.resource::<AssetServer>()?;
    let entry = server.index().by_path(path)?;
    Some((entry.uid.clone(), entry.importer.clone()))
}
