//! `.meta` 사이드카: 소스 에셋 옆에 놓는, UID와 임포트 설정을 담은 텍스트 파일.

use std::sync::atomic::{AtomicU64, Ordering};

use engine_reflect::{Reflect, ReflectError, Value, ron};

/// `.meta` 형식 버전.
pub const META_FORMAT: u32 = 1;

/// 텍스처 샘플링 방식.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Filter {
    /// 가장 가까운 텍셀 (픽셀 아트)
    #[default]
    Nearest,
    /// 선형 보간 (부드러운 그림)
    Linear,
}

/// 이미지 임포트 설정.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageSettings {
    /// 색 데이터가 sRGB인지 (노멀맵 같은 데이터는 false)
    pub srgb: bool,
    /// 확대·축소 시 샘플링
    pub filter: Filter,
}

impl Default for ImageSettings {
    fn default() -> Self {
        Self {
            srgb: true,
            filter: Filter::Nearest,
        }
    }
}

/// `.meta` 파일 하나.
#[derive(Reflect, Debug, Clone, PartialEq, Eq)]
pub struct MetaFile {
    /// 형식 버전
    pub format: u32,
    /// 바뀌지 않는 에셋 ID (`img_91be04d2`)
    pub uid: String,
    /// 임포터 이름 (`image`)
    pub importer: String,
    /// 임포트 설정
    pub settings: ImageSettings,
}

impl MetaFile {
    /// 소스 확장자에 맞는 새 메타 (새 UID).
    #[must_use]
    pub fn new_for(path: &str) -> Self {
        let extension = std::path::Path::new(path)
            .extension()
            .and_then(|e| e.to_str())
            .map_or_else(String::new, str::to_ascii_lowercase);
        if crate::index::GRAPH_SUFFIXES
            .iter()
            .any(|s| path.ends_with(s))
        {
            return Self {
                format: META_FORMAT,
                uid: new_uid("gph", path),
                importer: "graph".to_owned(),
                settings: ImageSettings::default(),
            };
        }
        if path.ends_with(crate::index::STRINGS_SUFFIX) {
            return Self {
                format: META_FORMAT,
                uid: new_uid("str", path),
                importer: "strings".to_owned(),
                settings: ImageSettings::default(),
            };
        }
        if extension == "ttf" || extension == "otf" {
            return Self {
                format: META_FORMAT,
                uid: new_uid("fnt", path),
                importer: "font".to_owned(),
                settings: ImageSettings::default(),
            };
        }
        if path.ends_with(crate::index::PARTICLE_SUFFIX) {
            return Self {
                format: META_FORMAT,
                uid: new_uid("ptc", path),
                importer: "particle".to_owned(),
                settings: ImageSettings::default(),
            };
        }
        if path.ends_with(crate::index::SKELETON_SUFFIX) {
            return Self {
                format: META_FORMAT,
                uid: new_uid("skl", path),
                importer: "skeleton".to_owned(),
                settings: ImageSettings::default(),
            };
        }
        if path.ends_with(crate::index::SHEET_SUFFIX) {
            return Self {
                format: META_FORMAT,
                uid: new_uid("sht", path),
                importer: "sheet".to_owned(),
                settings: ImageSettings::default(),
            };
        }
        if path.ends_with(crate::index::PREFAB_SUFFIX) {
            return Self {
                format: META_FORMAT,
                uid: new_uid("pfb", path),
                importer: "prefab".to_owned(),
                settings: ImageSettings::default(),
            };
        }
        if extension == "wav" || extension == "ogg" {
            return Self {
                format: META_FORMAT,
                uid: new_uid("snd", path),
                importer: "audio".to_owned(),
                settings: ImageSettings::default(),
            };
        }
        if extension == "gltf" || extension == "glb" {
            return Self {
                format: META_FORMAT,
                uid: new_uid("mdl", path),
                importer: "gltf".to_owned(),
                settings: ImageSettings::default(),
            };
        }
        if extension == "wgsl" {
            return Self {
                format: META_FORMAT,
                uid: new_uid("shd", path),
                importer: "shader".to_owned(),
                settings: ImageSettings::default(),
            };
        }
        if extension == "luau" {
            Self {
                format: META_FORMAT,
                uid: new_uid("scr", path),
                importer: "script".to_owned(),
                settings: ImageSettings::default(),
            }
        } else {
            Self::new_image(path)
        }
    }

    /// 새 이미지 메타 (새 UID).
    #[must_use]
    pub fn new_image(seed: &str) -> Self {
        Self {
            format: META_FORMAT,
            uid: new_uid("img", seed),
            importer: "image".to_owned(),
            settings: ImageSettings::default(),
        }
    }

    /// `.meta` 텍스트를 읽는다. 빠진 `settings` 필드는 기본값으로 채운다.
    ///
    /// # Errors
    /// 문법 오류나 타입 불일치.
    pub fn parse(text: &str) -> Result<Self, String> {
        let meta = Self::parse_with(
            text,
            Self {
                format: META_FORMAT,
                uid: String::new(),
                importer: "image".to_owned(),
                settings: ImageSettings::default(),
            },
        )?;
        if meta.uid.is_empty() {
            return Err("uid가 없습니다".to_owned());
        }
        Ok(meta)
    }

    /// `uid`가 빠진 `.meta`를 고쳐 읽는다. `bool`은 새 UID를 만들었는지.
    ///
    /// # Errors
    /// 문법 오류나 타입 불일치.
    pub fn parse_or_new_uid(text: &str, path: &str) -> Result<(Self, bool), String> {
        let fresh = Self::new_for(path);
        let mut meta = Self::parse_with(
            text,
            Self {
                uid: String::new(),
                ..fresh.clone()
            },
        )?;
        if meta.uid.is_empty() {
            meta.uid = fresh.uid;
            return Ok((meta, true));
        }
        Ok((meta, false))
    }

    fn parse_with(text: &str, defaults: Self) -> Result<Self, String> {
        let value = ron::from_str(text).map_err(|e| e.to_string())?;
        let merged = merge(defaults.to_value(), value);
        Self::from_value(&merged).map_err(|e: ReflectError| e.to_string())
    }

    /// 파일로 쓸 텍스트 (필드마다 한 줄).
    #[must_use]
    pub fn to_text(&self) -> String {
        if self.importer != "image" {
            return format!(
                "(
    format: {},
    uid: \"{}\",
    importer: \"{}\",
)
",
                self.format, self.uid, self.importer
            );
        }
        let settings = ron::to_string(&self.settings.to_value());
        format!(
            "(\n    format: {},\n    uid: \"{}\",\n    importer: \"{}\",\n    settings: {settings},\n)\n",
            self.format, self.uid, self.importer
        )
    }
}

/// 기본값 구조체에 주어진 필드를 덮어쓴다.
fn merge(defaults: Value, given: Value) -> Value {
    let given = match (&defaults, given) {
        (Value::Struct(_), Value::Enum { data, .. }) if matches!(*data, Value::Struct(_)) => *data,
        (_, other) => other,
    };
    match (defaults, given) {
        (Value::Struct(mut base), Value::Struct(fields)) => {
            for (key, value) in fields {
                if let Some(slot) = base.iter_mut().find(|(k, _)| *k == key) {
                    let old = std::mem::replace(&mut slot.1, Value::Unit);
                    slot.1 = merge(old, value);
                } else {
                    base.push((key, value));
                }
            }
            Value::Struct(base)
        }
        (_, given) => given,
    }
}

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// 새 UID: `<종류>_<16진 8자리>`.
#[must_use]
pub fn new_uid(kind: &str, seed: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let nanos = engine_platform::clock::unix_millis();
    let count = COUNTER.fetch_add(1, Ordering::Relaxed);
    for byte in seed
        .bytes()
        .chain(nanos.to_le_bytes())
        .chain(count.to_le_bytes())
    {
        hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
    }
    format!("{kind}_{:08x}", (hash >> 32) ^ (hash & 0xffff_ffff))
}

#[cfg(test)]
mod tests {
    use super::{Filter, MetaFile};

    #[test]
    fn meta_round_trips_and_fills_defaults() {
        let meta = MetaFile::new_image("images/ship.png");
        assert!(
            meta.uid.starts_with("img_") && meta.uid.len() == 12,
            "{}",
            meta.uid
        );
        let back = MetaFile::parse(&meta.to_text()).unwrap();
        assert_eq!(back, meta);

        let short = MetaFile::parse("(uid: \"img_00000001\", settings: (filter: Linear))").unwrap();
        assert!(short.settings.srgb, "빠진 필드는 기본값");
        assert_eq!(short.settings.filter, Filter::Linear);
        assert!(MetaFile::parse("(format: 1)").is_err(), "uid 필수");

        let script = MetaFile::new_for("scripts/coin.luau");
        assert!(script.uid.starts_with("scr_"), "{}", script.uid);
        assert!(
            !script.to_text().contains("settings"),
            "스크립트 메타에는 이미지 설정이 없다"
        );

        let (fixed, created) = MetaFile::parse_or_new_uid(
            "(format: 1, settings: (srgb: false, filter: Linear))",
            "images/a.png",
        )
        .unwrap();
        assert!(created && fixed.uid.starts_with("img_"), "{}", fixed.uid);
        assert_eq!(
            (fixed.settings.srgb, fixed.settings.filter),
            (false, Filter::Linear)
        );
        let (fixed, created) = MetaFile::parse_or_new_uid("(format: 1)", "scripts/a.luau").unwrap();
        assert!(created && fixed.uid.starts_with("scr_") && fixed.importer == "script");
        let (kept, created) =
            MetaFile::parse_or_new_uid(&script.to_text(), "scripts/coin.luau").unwrap();
        assert!(!created && kept == script);

        let sound = MetaFile::new_for("audio/hit.wav");
        assert!(sound.uid.starts_with("snd_"), "{}", sound.uid);
        assert_eq!(sound.importer, "audio");
    }
}
