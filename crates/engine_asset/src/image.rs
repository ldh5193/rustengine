//! 이미지 임포트: PNG → RGBA8, 그리고 임포트 캐시.
//!
//! 임포트 캐시 (설계 §4.7.1): `.cache/imported/<uid>.rgba`에 디코딩 결과를 저장하고, 원본 크기·수정 시각·설정이
//! 같으면 다음에는 PNG를 다시 풀지 않는다. UE의 DDC(Derived Data Cache), 유니티 `Library/`, 고도 `.godot/imported/`와
//! 같은 역할. git에서 제외되고 지워도 다시 만들어진다.

use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use crate::meta::ImageSettings;

/// CPU 메모리의 이미지 (RGBA8). GPU 업로드는 렌더러가 한다.
#[derive(Debug, Clone)]
pub struct Image {
    /// 너비 (픽셀).
    pub width: u32,
    /// 높이 (픽셀).
    pub height: u32,
    /// 픽셀 (행 우선, 위에서 아래).
    pub rgba: Arc<[u8]>,
    /// 임포트 설정.
    pub settings: ImageSettings,
    /// 바뀔 때마다 1씩 증가 (렌더러가 다시 올릴지 판단).
    pub version: u32,
}

const CACHE_MAGIC: &[u8; 6] = b"RIMG01";

/// PNG를 RGBA8로 푼다 (팔레트·회색조·16비트도 8비트 RGBA로).
///
/// # Errors
/// PNG가 아니거나 손상됐으면 원인.
pub fn decode_png(bytes: Vec<u8>) -> Result<(u32, u32, Vec<u8>), String> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let size = reader.output_buffer_size().ok_or("이미지가 너무 큽니다")?;
    let mut buffer = vec![0; size];
    let info = reader.next_frame(&mut buffer).map_err(|e| e.to_string())?;
    buffer.truncate(info.buffer_size());
    let rgba = match info.color_type {
        png::ColorType::Rgba => buffer,
        png::ColorType::Rgb => buffer
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|&[r, g, b]| [r, g, b, 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => buffer
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|&[g, a]| [g, g, g, a])
            .collect(),
        png::ColorType::Grayscale => buffer.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::Indexed => return Err("팔레트 변환 실패".to_owned()),
    };
    Ok((info.width, info.height, rgba))
}

/// 캐시가 유효한지 가르는 값: 원본 크기, 수정 시각(ns), 설정.
fn stamp(source: &Path, settings: ImageSettings) -> Option<[u8; 18]> {
    let (len, modified) = engine_platform::fs::stamp(source)?;
    let nanos = modified.duration_since(UNIX_EPOCH).ok()?.as_nanos();
    let nanos = u64::try_from(nanos).unwrap_or(u64::MAX);
    let mut out = [0u8; 18];
    out[..8].copy_from_slice(&len.to_le_bytes());
    out[8..16].copy_from_slice(&nanos.to_le_bytes());
    out[16] = u8::from(settings.srgb);
    out[17] = settings.filter as u8;
    Some(out)
}

/// 결과: 이미지와 캐시를 썼는지.
pub(crate) struct Imported {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub from_cache: bool,
}

/// 원본을 임포트한다. 캐시가 유효하면 캐시를, 아니면 PNG를 풀고 캐시를 갱신한다.
pub(crate) fn import(
    source: &Path,
    cache: &Path,
    settings: ImageSettings,
) -> Result<Imported, String> {
    let stamp = stamp(source, settings);
    if let (Some(stamp), Ok(bytes)) = (stamp, engine_platform::fs::read_bytes(cache))
        && let Some(hit) = read_cache(&bytes, &stamp)
    {
        return Ok(hit);
    }
    let bytes = engine_platform::fs::read_bytes(source)
        .map_err(|e| format!("{}: {e}", source.display()))?;
    let (width, height, rgba) = decode_png(bytes)?;
    if let Some(stamp) = stamp {
        let mut out = Vec::with_capacity(rgba.len() + 32);
        out.extend_from_slice(CACHE_MAGIC);
        out.extend_from_slice(&stamp);
        out.extend_from_slice(&width.to_le_bytes());
        out.extend_from_slice(&height.to_le_bytes());
        out.extend_from_slice(&rgba);
        if let Err(error) = engine_platform::fs::write_output_file(cache, &out) {
            tracing::debug!(path = %cache.display(), %error, "임포트 캐시를 쓸 수 없습니다");
        }
    }
    Ok(Imported {
        width,
        height,
        rgba,
        from_cache: false,
    })
}

fn read_cache(bytes: &[u8], stamp: &[u8; 18]) -> Option<Imported> {
    let rest = bytes.strip_prefix(CACHE_MAGIC.as_slice())?;
    let rest = rest.strip_prefix(stamp.as_slice())?;
    let (w, rest) = rest.split_first_chunk::<4>()?;
    let (h, rgba) = rest.split_first_chunk::<4>()?;
    let width = u32::from_le_bytes(*w);
    let height = u32::from_le_bytes(*h);
    (rgba.len() as u64 == u64::from(width) * u64::from(height) * 4).then(|| Imported {
        width,
        height,
        rgba: rgba.to_vec(),
        from_cache: true,
    })
}
