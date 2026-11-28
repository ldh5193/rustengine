//! 저장할 때 바꾸지 않은 부분의 원본 텍스트를 지킨다.
//!
//! 씬 파일은 사람이 손으로 쓰기도 한다(주석, 줄 맞춤). 문서 전체를 다시 쓰면 바꾸지 않은 엔티티까지 diff에 나온다.
//! 그래서 원본을 엔티티 블록 단위로 나눠 두고, 저장할 때 **바뀐 엔티티 블록만** 새로 쓴다.
//!
//! ```text
//! (                               ← 머리 (주석 포함, 그대로)
//!     format: 1,
//!     entities: {
//!         "player": (             ← 블록 시작: 8칸 들여쓰기 + "키": (
//!             ...
//!         ),                      ← 블록 끝: 8칸 들여쓰기 + ),
//!         // 주석                 ← 다음 블록의 앞부분으로 붙는다
//!         "slime": ( ... ),
//!     },                          ← 꼬리 (그대로)
//! )
//! ```
//!
//! 나누기가 실패하거나 결과를 다시 읽은 문서가 다르면 전체를 새로 쓴다 (안전한 쪽).

use engine_scene::{SceneDoc, SceneEntityDoc};

struct Block {
    key: String,
    /// 블록 앞 줄들 (주석·빈 줄).
    leading: Vec<String>,
    /// 블록 줄들 (시작 ~ 끝).
    body: Vec<String>,
}

struct Split {
    header: Vec<String>,
    blocks: Vec<Block>,
    footer: Vec<String>,
}

const INDENT: &str = "        ";

fn block_key(line: &str) -> Option<String> {
    let rest = line.strip_prefix(INDENT)?;
    if rest.starts_with(' ') {
        return None;
    }
    let rest = rest.strip_prefix('"')?;
    let end = rest.find("\": (")?;
    let after = &rest[end + 4..];
    after.trim().is_empty().then(|| rest[..end].to_owned())
}

fn is_block_end(line: &str) -> bool {
    line.strip_prefix(INDENT)
        .is_some_and(|r| r.trim_end() == "),")
}

fn split(text: &str) -> Option<Split> {
    let mut header = Vec::new();
    let mut blocks = Vec::new();
    let mut pending = Vec::new();
    let mut current: Option<Block> = None;
    for line in text.lines() {
        let line = line.trim_end_matches('\r').to_owned();
        if let Some(block) = current.as_mut() {
            let end = is_block_end(&line);
            block.body.push(line);
            if end {
                blocks.push(current.take()?);
            }
            continue;
        }
        if let Some(key) = block_key(&line) {
            let leading = if blocks.is_empty() {
                // 첫 블록 앞의 것은 머리
                header.append(&mut pending);
                Vec::new()
            } else {
                std::mem::take(&mut pending)
            };
            current = Some(Block {
                key,
                leading,
                body: vec![line],
            });
        } else {
            pending.push(line);
        }
    }
    if current.is_some() || blocks.is_empty() {
        return None;
    }
    Some(Split {
        header,
        blocks,
        footer: pending,
    })
}

/// 엔티티 하나를 새로 쓴 블록 줄들.
fn fresh_block(entity: &SceneEntityDoc) -> Vec<String> {
    let text = SceneDoc {
        entities: vec![entity.clone()],
    }
    .to_ron();
    split(&text)
        .and_then(|s| s.blocks.into_iter().next())
        .map_or_default(|b| b.body)
}

/// 원본 텍스트(`original`, 그것을 읽은 문서 `before`)를 바탕으로 `after`를 쓴다. 바뀌지 않은 엔티티는 원본 줄 그대로.
#[must_use]
pub fn render_preserving(original: &str, before: &SceneDoc, after: &SceneDoc) -> String {
    let Some(parts) = split(original) else {
        return after.to_ron();
    };
    let newline = if original.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut lines: Vec<String> = parts.header.clone();
    for entity in &after.entities {
        let old_block = parts.blocks.iter().find(|b| b.key == entity.key);
        let unchanged = before.entity(&entity.key) == Some(entity);
        match old_block {
            Some(block) if unchanged => {
                lines.extend(block.leading.iter().cloned());
                lines.extend(block.body.iter().cloned());
            }
            Some(block) => {
                lines.extend(block.leading.iter().cloned());
                lines.extend(fresh_block(entity));
            }
            None => lines.extend(fresh_block(entity)),
        }
    }
    lines.extend(parts.footer.iter().cloned());
    let mut text = lines.join(newline);
    if original.ends_with('\n') {
        text.push_str(newline);
    }
    // 안전 확인: 다시 읽은 문서가 같아야 한다
    match SceneDoc::parse(&text) {
        Ok(check) if check == *after => text,
        _ => after.to_ron(),
    }
}
