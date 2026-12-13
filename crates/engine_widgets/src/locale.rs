//! 다국어: 문자열 표(`*.strings.ron`)와 지금 로캘. UI 글자의 `{@키}`가 번역으로 바뀐다.

use std::collections::{BTreeMap, BTreeSet};

use engine_asset::AssetServer;
use engine_ecs::World;
use engine_reflect::Value;

use crate::UiError;

/// 문자열 표 하나 (`(locale: "ko", name: "한국어", strings: {"title.start": "시작"})`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StringTable {
    /// 로캘 코드 (`ko`, `en`)
    pub locale: String,
    /// 사람이 읽는 이름 (설정 메뉴에 보일 것)
    pub name: String,
    /// 키 → 글자 (글자 안에 바인딩 `{엔티티:컴포넌트.필드}`를 써도 된다)
    pub strings: BTreeMap<String, String>,
    /// 파일 (에셋 폴더 기준)
    pub path: String,
}

impl StringTable {
    /// RON 글자를 읽는다.
    ///
    /// # Errors
    /// 모양이 맞지 않으면 이유.
    pub fn parse(text: &str, path: &str) -> Result<Self, UiError> {
        let root = engine_reflect::ron::from_str(text).map_err(|source| UiError::TableSyntax {
            path: path.to_owned(),
            source,
        })?;
        let Value::Struct(fields) = root else {
            return Err(UiError::TableShape(path.to_owned()));
        };
        let mut table = Self {
            path: path.to_owned(),
            ..Self::default()
        };
        for (name, value) in fields {
            match (name.as_str(), value) {
                ("locale", Value::String(s)) => table.locale = s,
                ("name", Value::String(s)) => table.name = s,
                ("strings", Value::Map(pairs)) => {
                    for (k, v) in pairs {
                        match (k, v) {
                            (Value::String(k), Value::String(v)) => {
                                table.strings.insert(k, v);
                            }
                            _ => return Err(UiError::TableStrings(path.to_owned())),
                        }
                    }
                }
                (other, _) => {
                    return Err(UiError::TableItem {
                        path: path.to_owned(),
                        item: other.to_owned(),
                    });
                }
            }
        }
        if table.locale.is_empty() {
            return Err(UiError::TableLocale(path.to_owned()));
        }
        if table.name.is_empty() {
            table.name.clone_from(&table.locale);
        }
        Ok(table)
    }
}

/// 다국어 리소스: 표들과 지금 로캘, 빠진 키.
#[derive(Debug, Clone, Default)]
pub struct Localization {
    /// 지금 로캘 코드
    pub locale: String,
    /// 로캘 코드 → 표
    pub tables: BTreeMap<String, StringTable>,
    /// 찾지 못한 키 (로캘, 키)
    pub missing: BTreeSet<(String, String)>,
    /// 표 읽기 오류
    pub errors: Vec<String>,
    /// 표나 로캘이 바뀔 때마다 오른다
    pub revision: u64,
    loaded: bool,
}

impl Localization {
    /// 처음 로캘을 정한다 (그 표가 있으면 그대로 쓴다).
    #[must_use]
    pub fn with_locale(code: &str) -> Self {
        Self {
            locale: code.to_owned(),
            ..Self::default()
        }
    }

    /// 지금 로캘의 글자.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&str> {
        self.tables
            .get(&self.locale)
            .and_then(|t| t.strings.get(key))
            .map(String::as_str)
    }

    /// 지금 로캘의 글자 (없으면 키 그대로, 빠진 키로 남긴다).
    pub fn tr(&mut self, key: &str) -> String {
        if let Some(text) = self.get(key) {
            return text.to_owned();
        }
        self.missing.insert((self.locale.clone(), key.to_owned()));
        key.to_owned()
    }

    /// 로캘을 바꾼다 (코드 또는 표 이름). 바꿨으면 `true`.
    pub fn set_locale(&mut self, code_or_name: &str) -> bool {
        let found = self
            .tables
            .values()
            .find(|t| t.locale == code_or_name || t.name == code_or_name)
            .map(|t| t.locale.clone());
        match found {
            Some(code) if code != self.locale => {
                self.locale = code;
                self.revision += 1;
                true
            }
            _ => false,
        }
    }
}

/// 처음에 표를 모두 읽고, 파일이 바뀌면 그 표를 다시 읽는다 (`First`).
pub(crate) fn load_tables(world: &mut World) {
    let Some(mut loc) = world.remove_resource::<Localization>() else {
        return;
    };
    if let Some(server) = world.resource_mut::<AssetServer>() {
        let changed = server.take_changed("strings");
        if !loc.loaded || !changed.is_empty() {
            let ids: Vec<engine_asset::AssetId> = if loc.loaded {
                changed
            } else {
                let refs: Vec<engine_asset::AssetRef> = server
                    .index()
                    .iter()
                    .filter(|e| e.importer == "strings")
                    .map(|e| engine_asset::AssetRef {
                        uid: Some(e.uid.clone()),
                        path: e.path.clone(),
                    })
                    .collect();
                refs.iter().filter_map(|r| server.resolve(r)).collect()
            };
            for id in ids {
                let path = server.entry(id).map_or_default(|e| e.path.clone());
                let parsed = server
                    .read_text(id)
                    .map_err(UiError::from)
                    .and_then(|text| StringTable::parse(&text, &path));
                match parsed {
                    Ok(table) => {
                        tracing::info!(%path, locale = %table.locale, keys = table.strings.len(), "문자열 표");
                        loc.errors.retain(|e| !e.starts_with(&path));
                        loc.tables.insert(table.locale.clone(), table);
                    }
                    Err(error) => {
                        tracing::warn!(%error, "문자열 표를 읽지 못했습니다");
                        loc.errors.push(error.to_string());
                    }
                }
            }
            loc.loaded = true;
            loc.revision += 1;
            loc.missing.clear();
            if !loc.tables.contains_key(&loc.locale)
                && let Some(first) = loc.tables.keys().next().cloned()
            {
                loc.locale = first;
            }
        }
    }
    world.insert_resource(loc);
}
