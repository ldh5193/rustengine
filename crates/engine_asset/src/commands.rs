//! 에셋 명령: 목록, 다시 불러오기, 다시 색인.

use engine_command::{Access, Command, CommandContext, CommandError, Json, codes, json};
use engine_reflect::Reflect;

use crate::{AssetId, AssetRef, AssetServer, Assets, Image, LoadState};

fn server<'a>(ctx: &'a mut CommandContext<'_>) -> Result<&'a mut AssetServer, CommandError> {
    ctx.world.resource_mut::<AssetServer>().ok_or_else(|| {
        CommandError::new(codes::INTERNAL, "AssetServer가 없습니다 (AssetPlugin 필요)")
    })
}

/// 에셋 목록: UID, 경로, 로딩 상태, 크기.
#[derive(Reflect, Default)]
pub struct AssetList {
    /// 경로나 UID에 이 글자가 들어간 것만
    filter: Option<String>,
}

impl Command for AssetList {
    const NAME: &'static str = "asset.list";
    const ACCESS: Access = Access::Read;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let images = ctx.world.resource::<Assets<Image>>();
        let server = ctx
            .world
            .resource::<AssetServer>()
            .ok_or_else(|| CommandError::new(codes::INTERNAL, "AssetServer가 없습니다"))?;
        let needle = self.filter.unwrap_or_default();
        let rows: Vec<Json> = server
            .index()
            .iter()
            .filter(|e| e.path.contains(&needle) || e.uid.contains(&needle))
            .map(|e| {
                let id = AssetId::from_uid(&e.uid);
                let state = match server.state(id) {
                    None => "unloaded".to_owned(),
                    Some(LoadState::Loading) => "loading".to_owned(),
                    Some(LoadState::Loaded) => "loaded".to_owned(),
                    Some(LoadState::Failed(why)) => format!("failed: {why}"),
                };
                let image = images.and_then(|i| i.get(id));
                json!({
                    "uid": e.uid, "path": e.path, "importer": e.importer, "state": state,
                    "size": image.map(|i| [i.width, i.height]),
                    "version": image.map(|i| i.version),
                })
            })
            .collect();
        let issues: Vec<Json> = server
            .index()
            .issues
            .iter()
            .map(|i| json!({ "path": i.path, "message": i.message }))
            .collect();
        Ok(
            json!({ "root": server.root().display().to_string(), "count": rows.len(), "assets": rows, "issues": issues }),
        )
    }
}

/// 에셋을 다시 불러온다 (파일을 고친 뒤 감시를 기다리지 않고 바로).
#[derive(Reflect, Default)]
pub struct AssetReload {
    /// UID 또는 경로 (예: `images/ship.png`)
    asset: String,
}

impl Command for AssetReload {
    const NAME: &'static str = "asset.reload";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let reference = if self.asset.contains('/') || self.asset.contains('.') {
            AssetRef::path(self.asset.clone())
        } else {
            AssetRef {
                uid: Some(self.asset.clone()),
                path: String::new(),
            }
        };
        let mut images = ctx
            .world
            .remove_resource::<Assets<Image>>()
            .unwrap_or_default();
        let result = server(ctx).and_then(|server| {
            let id = server.resolve(&reference).ok_or_else(|| {
                CommandError::new(
                    codes::INVALID_ARGS,
                    format!("`{}` 에셋이 없습니다", self.asset),
                )
                .hint("asset.list로 UID·경로를 확인하세요")
            })?;
            server.reload(id, &mut images);
            Ok(json!({ "asset": self.asset, "state": format!("{:?}", server.state(id)) }))
        });
        ctx.world.insert_resource(images);
        result
    }
}

/// 에셋 폴더를 다시 색인한다 (파일을 옮기거나 새 PNG를 넣었을 때). 새 PNG에는 `.meta`가 만들어진다.
#[derive(Reflect, Default)]
pub struct AssetRescan;

impl Command for AssetRescan {
    const NAME: &'static str = "asset.rescan";
    const ACCESS: Access = Access::Write;

    fn run(self, ctx: &mut CommandContext<'_>) -> Result<Json, CommandError> {
        let server = server(ctx)?;
        server.rescan();
        Ok(json!({ "assets": server.index().len(), "issues": server.index().issues.len() }))
    }
}
