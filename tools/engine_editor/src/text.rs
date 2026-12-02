//! 저장할 때 바뀐 엔티티 블록만 새로 쓰고 나머지 원본 텍스트(주석·줄 맞춤)는 지킨다.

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
    match SceneDoc::parse(&text) {
        Ok(check) if check == *after => text,
        _ => after.to_ron(),
    }
}
