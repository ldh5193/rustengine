//! 사용자 셰이더 파일: 글자를 읽어 캐시하고, 파일이 바뀌면 다시 읽는다 (2D 머티리얼·3D 표면 셰이더 공용).

use std::collections::HashMap;
use std::sync::Arc;

use engine_asset::{AssetId, AssetServer};

/// 사용자 셰이더 (바뀔 때마다 `revision`이 오른다).
#[derive(Debug, Clone)]
pub(crate) struct ShaderData {
    pub id: u64,
    pub revision: u64,
    pub path: String,
    pub source: Result<Arc<str>, String>,
}

/// 읽은 셰이더 글자 캐시.
#[derive(Debug, Default)]
pub(crate) struct ShaderCache {
    entries: HashMap<u64, ShaderData>,
    next: u64,
}

impl ShaderCache {
    /// 셰이더 글자 (처음이거나 파일이 바뀐 뒤면 읽는다).
    pub(crate) fn load(
        &mut self,
        server: &mut AssetServer,
        id: AssetId,
        path: &str,
    ) -> &ShaderData {
        if !self.entries.contains_key(&id.0) {
            self.next += 1;
            let source = server.read_text(id).map(Arc::from);
            self.entries.insert(
                id.0,
                ShaderData {
                    id: id.0,
                    revision: self.next,
                    path: path.to_owned(),
                    source: source.map_err(|e| e.to_string()),
                },
            );
        }
        &self.entries[&id.0]
    }

    /// 읽어 둔 셰이더 (없으면 `None`).
    pub(crate) fn get(&self, id: u64) -> Option<&ShaderData> {
        self.entries.get(&id)
    }

    /// 파일이 바뀐 셰이더를 잊는다 (다음에 다시 읽는다).
    pub(crate) fn forget(&mut self, id: AssetId) {
        self.entries.remove(&id.0);
    }
}
