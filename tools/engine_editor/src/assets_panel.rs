//! 에셋 브라우저: 폴더 목록, 이미지 썸네일, 뷰포트로 끌어 놓기, 씬 더블클릭 = 열기.

use std::collections::{BTreeSet, HashMap};

use engine_asset::{AssetRef, AssetServer, Assets, Image};
use engine_ecs::World;
use engine_ui::egui;

use crate::actions::Action;
use crate::{AssetKind, Dialog, EditorState};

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
pub fn show(
    ui: &mut egui::Ui,
    world: &mut World,
    state: &mut EditorState,
    actions: &mut Vec<Action>,
) {
    let items = collect_items(world, state);
    let folders = folders_of(&items);
    let ctx = ui.ctx().clone();
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut state.asset_filter)
                .hint_text("검색 (모든 폴더)")
                .desired_width(180.0),
        );
        let prefix = if state.folder.is_empty() {
            String::new()
        } else {
            format!("{}/", state.folder)
        };
        ui.menu_button("+ 새로 만들기", |ui| {
            if ui.button("씬").clicked() {
                let path = format!("{prefix}new");
                state.dialog = Some(Dialog::NewAsset(AssetKind::Scene, path));
                ui.close();
            }
            if ui.button("Luau 스크립트").clicked() {
                let path = format!("{prefix}new");
                state.dialog = Some(Dialog::NewAsset(AssetKind::Script, path));
                ui.close();
            }
        });
        ui.weak("바깥 파일을 창에 끌어 놓으면 이 폴더로 들여옵니다");
    });
    let filter = state.asset_filter.to_lowercase();
    ui.horizontal_top(|ui| {
        folder_list(ui, &folders, state);
        ui.separator();
        egui::ScrollArea::vertical()
            .id_salt("asset_items")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for item in &items {
                        let shown = if filter.is_empty() {
                            folder_of(&item.path) == state.folder
                        } else {
                            item.path.to_lowercase().contains(&filter)
                        };
                        if shown {
                            item_tile(ui, world, &ctx, item, state, actions);
                        }
                    }
                });
            });
    });
}

/// 색인의 에셋과 씬·프리팹 파일을 경로순으로 모은다.
fn collect_items(world: &World, state: &EditorState) -> Vec<Item> {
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
    items
}

/// 항목들이 들어 있는 폴더와 그 조상 폴더.
fn folders_of(items: &[Item]) -> BTreeSet<String> {
    let mut folders: BTreeSet<String> = BTreeSet::new();
    for item in items {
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
    folders
}

/// 왼쪽 폴더 목록: 클릭하면 그 폴더를 본다.
fn folder_list(ui: &mut egui::Ui, folders: &BTreeSet<String>, state: &mut EditorState) {
    ui.vertical(|ui| {
        ui.set_width(160.0);
        egui::ScrollArea::vertical()
            .id_salt("asset_folders")
            .show(ui, |ui| {
                for folder in folders {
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
}

/// 항목 하나: 썸네일(또는 종류 글자)과 이름, 끌기·더블클릭 처리.
fn item_tile(
    ui: &mut egui::Ui,
    world: &mut World,
    ctx: &egui::Context,
    item: &Item,
    state: &mut EditorState,
    actions: &mut Vec<Action>,
) {
    let payload = AssetPayload {
        path: item.path.clone(),
        uid: item.uid.clone(),
        importer: item.importer.clone(),
    };
    let texture = (item.importer == "image")
        .then(|| thumbnail(world, ctx, &item.uid, &item.path))
        .flatten();
    let id = ui.scope_id().with(("asset", &item.path));
    let response = ui
        .dnd_drag_source(id, payload, |ui| item_face(ui, texture.as_ref(), item))
        .response
        .on_hover_text(format!("{}\n{} {}", item.path, item.importer, item.uid));
    if response.double_clicked() && (item.importer == "scene" || item.importer == "prefab") {
        actions.push(Action::Open(item.path.clone().into()));
    } else if response.double_clicked()
        && matches!(item.importer.as_str(), "particle" | "sheet" | "image")
    {
        actions.push(Action::PreviewAsset(item.path.clone(), None));
    } else if response.double_clicked() && is_text(&item.importer) {
        actions.push(Action::OpenCode(item.path.clone().into(), None));
    }
    response.context_menu(|ui| item_menu(ui, world, item, state, actions));
}

/// 코드 편집기로 열 수 있는 글 에셋인지.
fn is_text(importer: &str) -> bool {
    !matches!(importer, "image" | "gltf" | "audio" | "font")
}

/// 오른쪽 클릭 메뉴: 열기, 탐색기, 옮기기, 지우기.
fn item_menu(
    ui: &mut egui::Ui,
    world: &World,
    item: &Item,
    state: &mut EditorState,
    actions: &mut Vec<Action>,
) {
    let Some(assets) = world
        .resource::<crate::project::Project>()
        .map(|p| p.assets.clone())
    else {
        return;
    };
    let file = assets.join(&item.path);
    if is_text(&item.importer) && ui.button("코드 편집기로 열기").clicked() {
        actions.push(Action::OpenCode(file.clone(), None));
        ui.close();
    }
    if ui.button("외부 편집기로 열기").clicked() {
        actions.push(Action::OpenExternal(Some(file.clone()), 1));
        ui.close();
    }
    if ui.button("탐색기에서 보기").clicked() {
        actions.push(Action::Reveal(file));
        ui.close();
    }
    if ui.button("경로 복사").clicked() {
        ui.ctx().copy_text(item.path.clone());
        ui.close();
    }
    ui.separator();
    if ui.button("옮기기 · 이름 바꾸기…").clicked() {
        state.dialog = Some(Dialog::MoveAsset(item.path.clone(), item.path.clone()));
        ui.close();
    }
    if ui.button("지우기…").clicked() {
        let refs = engine_project::assets::count_refs(&assets, &item.path);
        state.dialog = Some(Dialog::DeleteAsset(item.path.clone(), refs));
        ui.close();
    }
}

/// 항목의 그림과 이름.
fn item_face(ui: &mut egui::Ui, texture: Option<&egui::TextureHandle>, item: &Item) {
    ui.vertical(|ui| {
        ui.set_width(72.0);
        match texture {
            Some(t) => {
                ui.add(egui::Image::new(t).fit_to_exact_size(egui::vec2(48.0, 48.0)));
            }
            None => {
                ui.label(egui::RichText::new(icon(&item.importer)).size(13.0));
            }
        }
        ui.add(egui::Label::new(egui::RichText::new(&item.name).small()).truncate());
    });
}

/// 테스트·명령용: 경로 → (UID, 임포터).
#[must_use]
pub fn lookup(world: &World, path: &str) -> Option<(String, String)> {
    let server = world.resource::<AssetServer>()?;
    let entry = server.index().by_path(path)?;
    Some((entry.uid.clone(), entry.importer.clone()))
}
