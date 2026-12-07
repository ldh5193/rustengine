//! `rengine asset import-aseprite`: Aseprite가 내보낸 JSON(배열·해시 모두)에서 `*.sheet.ron`을 만든다.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use engine_anim::{PlayMode, SheetClip, SpriteSheet};
use engine_asset::AssetRef;
use engine_graphics::ImageRect;
use engine_reflect::{Reflect, ron};
use serde_json::Value;

/// 읽은 프레임 하나: 영역과 시간(초).
struct Frame {
    rect: ImageRect,
    seconds: f32,
}

fn frames(json: &Value) -> Result<Vec<Frame>> {
    let read = |f: &Value| -> Option<Frame> {
        let r = &f["frame"];
        #[expect(clippy::cast_possible_truncation, reason = "픽셀·밀리초")]
        let num = |v: &Value| v.as_f64().map(|n| n as f32);
        Some(Frame {
            rect: ImageRect {
                x: num(&r["x"])?,
                y: num(&r["y"])?,
                w: num(&r["w"])?,
                h: num(&r["h"])?,
            },
            seconds: num(&f["duration"]).unwrap_or(100.0) / 1000.0,
        })
    };
    let list: Vec<Frame> = match &json["frames"] {
        Value::Array(items) => items.iter().filter_map(read).collect(),
        Value::Object(map) => map.values().filter_map(read).collect(),
        _ => bail!("`frames`가 배열·객체가 아닙니다 (Aseprite의 Export Sprite Sheet → JSON Data)"),
    };
    if list.is_empty() {
        bail!("프레임이 없습니다");
    }
    Ok(list)
}

fn clips(json: &Value, frames: &[Frame]) -> Vec<SheetClip> {
    let tags = json["meta"]["frameTags"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let last = u32::try_from(frames.len().saturating_sub(1)).unwrap_or(0);
    let make = |name: String, from: u32, to: u32, direction: &str| {
        let (from, to) = (from.min(last), to.min(last));
        let mut order: Vec<u32> = (from..=to).collect();
        if direction == "reverse" {
            order.reverse();
        }
        let durations: Vec<f32> = order.iter().map(|&i| frames[i as usize].seconds).collect();
        let even = durations.windows(2).all(|w| (w[0] - w[1]).abs() < 1e-6);
        SheetClip {
            name,
            fps: 1.0 / durations.first().copied().unwrap_or(0.1).max(1e-3),
            durations: if even { Vec::new() } else { durations },
            frames: order,
            mode: if direction == "pingpong" {
                PlayMode::PingPong
            } else {
                PlayMode::Loop
            },
            ..SheetClip::default()
        }
    };
    if tags.is_empty() {
        return vec![make("default".to_owned(), 0, last, "forward")];
    }
    tags.iter()
        .filter_map(|t| {
            let num = |k: &str| t[k].as_u64().and_then(|v| u32::try_from(v).ok());
            Some(make(
                t["name"].as_str()?.to_owned(),
                num("from")?,
                num("to")?,
                t["direction"].as_str().unwrap_or("forward"),
            ))
        })
        .collect()
}

/// JSON 파일 → 시트 파일. 이미지 경로는 에셋 폴더 기준으로 바꾼다. 만든 시트 파일 경로.
///
/// # Errors
/// 파일을 읽거나 쓸 수 없거나 Aseprite JSON 모양이 아니면.
pub fn import(json_path: &Path, assets: &Path, out: Option<&Path>) -> Result<PathBuf> {
    let text = std::fs::read_to_string(json_path)
        .with_context(|| format!("{} 읽기 실패", json_path.display()))?;
    let json: Value = serde_json::from_str(&text).context("JSON 형식 오류")?;
    let frames = frames(&json)?;
    let image_name = json["meta"]["image"]
        .as_str()
        .context("`meta.image`가 없습니다")?;
    let image = json_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(image_name);
    let relative = engine_asset::relative(assets, &image);
    let sheet = SpriteSheet {
        image: AssetRef::path(relative),
        rects: frames.iter().map(|f| f.rect).collect(),
        clips: clips(&json, &frames),
        ..SpriteSheet::default()
    };
    let target = out.map_or_else(|| json_path.with_extension("sheet.ron"), Path::to_path_buf);
    let body = ron::to_string(&sheet.to_value());
    let file = format!(
        "// {} 에서 가져옴 (rengine asset import-aseprite). 다시 가져오면 덮어쓴다.\n{body}\n",
        json_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("aseprite")
    );
    std::fs::write(&target, file).with_context(|| format!("{} 쓰기 실패", target.display()))?;
    SpriteSheet::parse(&std::fs::read_to_string(&target)?)
        .map_err(|e| anyhow::anyhow!("만든 시트가 검사를 통과하지 못함: {e}"))?;
    Ok(target)
}
