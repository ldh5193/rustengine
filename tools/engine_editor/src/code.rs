//! 코드 편집기: 텍스트 에셋(Luau·RON·WGSL)과 Rust 소스를 에디터 안에서 열고 고치고 저장한다.

use std::path::{Path, PathBuf};

use engine_ecs::World;
use engine_ui::egui;

use crate::EditorState;
use crate::project::{self, Project};

/// 구문 강조에 쓰는 언어.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Language {
    /// Luau 스크립트.
    Luau,
    /// Rust 소스.
    Rust,
    /// RON 씬·프리팹·에셋.
    Ron,
    /// WGSL 셰이더.
    Wgsl,
    /// TOML 설정.
    Toml,
    /// 그 밖의 글.
    Plain,
}

impl Language {
    /// 파일 이름으로 고른다.
    #[must_use]
    pub fn of(path: &Path) -> Self {
        match path.extension().and_then(|e| e.to_str()) {
            Some("luau" | "lua") => Self::Luau,
            Some("rs") => Self::Rust,
            Some("ron" | "meta" | "json") => Self::Ron,
            Some("wgsl") => Self::Wgsl,
            Some("toml") => Self::Toml,
            _ => Self::Plain,
        }
    }

    fn keywords(self) -> &'static [&'static str] {
        match self {
            Self::Luau => &[
                "and", "break", "continue", "do", "else", "elseif", "end", "export", "false",
                "for", "function", "if", "in", "local", "nil", "not", "or", "repeat", "return",
                "then", "true", "type", "until", "while",
            ],
            Self::Rust => &[
                "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else",
                "enum", "extern", "false", "fn", "for", "if", "impl", "in", "let", "loop", "match",
                "mod", "move", "mut", "pub", "ref", "return", "self", "Self", "static", "struct",
                "super", "trait", "true", "type", "unsafe", "use", "where", "while",
            ],
            Self::Wgsl => &[
                "alias", "break", "const", "continue", "else", "false", "fn", "for", "if", "let",
                "loop", "override", "return", "struct", "switch", "true", "var", "while",
            ],
            Self::Ron => &["true", "false", "Some", "None"],
            Self::Toml => &["true", "false"],
            Self::Plain => &[],
        }
    }

    fn line_comment(self) -> &'static str {
        match self {
            Self::Luau => "--",
            Self::Toml => "#",
            Self::Plain => "",
            Self::Rust | Self::Ron | Self::Wgsl => "//",
        }
    }

    fn block_comment(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::Luau => Some(("--[[", "]]")),
            Self::Rust | Self::Ron | Self::Wgsl => Some(("/*", "*/")),
            Self::Toml | Self::Plain => None,
        }
    }
}

/// 구문 조각의 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Token {
    /// 보통 글자.
    Text,
    /// 주석.
    Comment,
    /// 문자열.
    String,
    /// 수.
    Number,
    /// 예약어.
    Keyword,
}

/// 글을 구문 조각으로 나눈다 (바이트 길이, 종류). 길이를 모두 더하면 글 길이와 같다.
#[must_use]
pub fn tokenize(text: &str, language: Language) -> Vec<(usize, Token)> {
    let bytes = text.as_bytes();
    let mut out: Vec<(usize, Token)> = Vec::new();
    let mut push = |len: usize, token: Token| match out.last_mut() {
        Some((n, last)) if *last == token => *n += len,
        _ => out.push((len, token)),
    };
    let line = language.line_comment();
    let block = language.block_comment();
    let quotes: &[u8] = if language == Language::Luau {
        b"\"'"
    } else {
        b"\""
    };
    let mut i = 0;
    while i < bytes.len() {
        let rest = &text[i..];
        if let Some((open, close)) = block
            && rest.starts_with(open)
        {
            let len = rest[open.len()..]
                .find(close)
                .map_or(rest.len(), |end| open.len() + end + close.len());
            push(len, Token::Comment);
            i += len;
        } else if !line.is_empty() && rest.starts_with(line) {
            let len = rest.find('\n').unwrap_or(rest.len());
            push(len, Token::Comment);
            i += len;
        } else if quotes.contains(&bytes[i]) {
            let quote = bytes[i];
            let mut end = i + 1;
            while end < bytes.len() && bytes[end] != quote && bytes[end] != b'\n' {
                end += if bytes[end] == b'\\' { 2 } else { 1 };
            }
            let len = (end + 1).min(bytes.len()) - i;
            push(len, Token::String);
            i += len;
        } else if bytes[i].is_ascii_digit() {
            let len = rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '_'))
                .unwrap_or(rest.len());
            push(len, Token::Number);
            i += len;
        } else if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            let len = rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .unwrap_or(rest.len());
            let word = &rest[..len];
            let token = if language.keywords().contains(&word) {
                Token::Keyword
            } else {
                Token::Text
            };
            push(len, token);
            i += len;
        } else {
            let len = rest.chars().next().map_or(1, char::len_utf8);
            push(len, Token::Text);
            i += len;
        }
    }
    out
}

/// 구문 강조한 글 배치.
#[must_use]
pub fn highlight(text: &str, language: Language, font: &egui::FontId) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let mut at = 0;
    for (len, token) in tokenize(text, language) {
        let color = match token {
            Token::Text => egui::Color32::from_rgb(212, 212, 212),
            Token::Comment => egui::Color32::from_rgb(106, 153, 85),
            Token::String => egui::Color32::from_rgb(206, 145, 120),
            Token::Number => egui::Color32::from_rgb(181, 206, 168),
            Token::Keyword => egui::Color32::from_rgb(86, 156, 214),
        };
        job.append(
            &text[at..at + len],
            0.0,
            egui::TextFormat::simple(font.clone(), color),
        );
        at += len;
    }
    job
}

/// 열린 파일 하나.
#[derive(Debug, Clone)]
pub struct CodeFile {
    /// 실제 경로.
    pub path: PathBuf,
    /// 보여 주는 이름 (에셋 폴더 또는 프로젝트 폴더 기준).
    pub shown: String,
    /// 편집 중인 글.
    pub text: String,
    /// 마지막으로 읽거나 쓴 글.
    pub saved: String,
    /// 저장할 때 찾은 오류 (줄 번호, 원인).
    pub error: Option<(usize, String)>,
    /// 다음에 그릴 때 커서를 옮길 줄 (1부터).
    pub goto: Option<usize>,
}

impl CodeFile {
    /// 저장하지 않은 변경이 있는지.
    #[must_use]
    pub fn dirty(&self) -> bool {
        self.text != self.saved
    }

    /// 구문 강조 언어.
    #[must_use]
    pub fn language(&self) -> Language {
        Language::of(&self.path)
    }
}

/// 코드 편집기 상태.
#[derive(Debug, Default)]
pub struct CodeEditor {
    /// 열린 파일들.
    pub files: Vec<CodeFile>,
    /// 보고 있는 파일 번호.
    pub active: usize,
    /// 창이 보이는지.
    pub visible: bool,
}

impl CodeEditor {
    /// 저장하지 않은 파일이 있는지.
    #[must_use]
    pub fn dirty(&self) -> bool {
        self.files.iter().any(CodeFile::dirty)
    }

    /// 경로로 열린 파일 번호를 찾는다.
    #[must_use]
    pub fn index_of(&self, path: &Path) -> Option<usize> {
        self.files.iter().position(|f| f.path == path)
    }
}

/// 경로를 실제 파일로 푼다: 그대로 있으면 그대로, 아니면 에셋 폴더, 그다음 프로젝트 폴더 기준.
fn locate(world: &World, path: &Path) -> PathBuf {
    let Some(project) = world.resource::<Project>() else {
        return path.to_path_buf();
    };
    let in_assets = project::resolve(&project.assets, path);
    if engine_platform::fs::exists(&in_assets) || path.is_absolute() {
        return in_assets;
    }
    let in_root = project.root.join(path);
    if engine_platform::fs::exists(&in_root) {
        in_root
    } else {
        in_assets
    }
}

/// 보여 줄 이름: 에셋 폴더 기준, 아니면 프로젝트 폴더 기준, 아니면 전체 경로.
fn shown_name(world: &World, path: &Path) -> String {
    let relative = world.resource::<Project>().and_then(|p| {
        path.strip_prefix(&p.assets)
            .or_else(|_| path.strip_prefix(&p.root))
            .ok()
    });
    relative
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn log(world: &mut World, line: impl Into<String>) {
    if let Some(s) = world.resource_mut::<EditorState>() {
        s.log(line);
    }
}

/// 파일을 열고(이미 열려 있으면 그 탭으로) 창을 보인다.
pub fn open(world: &mut World, path: &Path, line: Option<usize>) {
    let file = locate(world, path);
    let existing = world
        .resource::<CodeEditor>()
        .and_then(|c| c.index_of(&file));
    let index = match existing {
        Some(index) => Some(index),
        None => match engine_platform::fs::read_text(&file) {
            Ok(text) => {
                let shown = shown_name(world, &file);
                world.resource_mut::<CodeEditor>().map(|c| {
                    c.files.push(CodeFile {
                        path: file.clone(),
                        shown,
                        saved: text.clone(),
                        text,
                        error: None,
                        goto: None,
                    });
                    c.files.len() - 1
                })
            }
            Err(e) => {
                log(world, format!("코드 열기 실패 {}: {e}", file.display()));
                None
            }
        },
    };
    if let (Some(index), Some(code)) = (index, world.resource_mut::<CodeEditor>()) {
        code.active = index;
        code.visible = true;
        if let Some(open) = code.files.get_mut(index) {
            open.goto = line;
        }
    }
}

/// 열린 파일의 글을 바꾼다 (열려 있지 않으면 먼저 연다).
pub fn set_text(world: &mut World, path: &Path, text: String) {
    open(world, path, None);
    let file = locate(world, path);
    if let Some(code) = world.resource_mut::<CodeEditor>()
        && let Some(index) = code.index_of(&file)
    {
        code.files[index].text = text;
    }
}

/// `경로:줄: 원인` 꼴 오류에서 줄 번호와 원인을 뽑는다.
pub(crate) fn parse_error(message: &str) -> (usize, String) {
    let mut rest = message;
    while let Some((_, after)) = rest.split_once(':') {
        if let Some((line, reason)) = after.split_once(':')
            && let Ok(line) = line.trim().parse()
        {
            return (line, reason.trim().to_owned());
        }
        rest = after;
    }
    (1, message.to_owned())
}

/// 파일을 저장한다 (`None` = 보고 있는 파일). Luau는 문법을 검사해 오류를 남긴다.
pub fn save(world: &mut World, path: Option<&Path>) {
    let located = path.map(|p| locate(world, p));
    let Some(code) = world.resource_mut::<CodeEditor>() else {
        return;
    };
    let index = match &located {
        Some(file) => code.index_of(file),
        None => (code.active < code.files.len()).then_some(code.active),
    };
    let Some(file) = index.and_then(|i| code.files.get_mut(i)) else {
        log(world, "저장할 코드 파일이 열려 있지 않습니다");
        return;
    };
    let line = match engine_platform::fs::write_output_file(&file.path, file.text.as_bytes()) {
        Ok(()) => {
            file.saved.clone_from(&file.text);
            file.error = (file.language() == Language::Luau)
                .then(|| engine_script::types::compile_check(&file.shown, &file.text).err())
                .flatten()
                .map(|e| parse_error(&e.to_string()));
            match &file.error {
                Some((line, message)) => {
                    format!("코드 저장: {} — 문법 오류 {line}줄: {message}", file.shown)
                }
                None => format!("코드 저장: {}", file.shown),
            }
        }
        Err(e) => format!("코드 저장 실패 {}: {e}", file.shown),
    };
    let rust = file.language() == Language::Rust;
    log(world, line);
    let playing = world
        .resource::<crate::play::PlaySession>()
        .is_some_and(|p| p.state == crate::play::PlayState::Running);
    if rust && playing {
        crate::play::reload(world);
    }
}

/// 파일을 닫는다 (저장하지 않은 내용은 버린다).
pub fn close(world: &mut World, path: &Path) {
    let file = locate(world, path);
    if let Some(code) = world.resource_mut::<CodeEditor>()
        && let Some(index) = code.index_of(&file)
    {
        code.files.remove(index);
        code.active = code.active.min(code.files.len().saturating_sub(1));
        if code.files.is_empty() {
            code.visible = false;
        }
    }
}

/// 바뀐 파일을 모두 저장한다.
pub fn save_all(world: &mut World) {
    let dirty: Vec<PathBuf> = world.resource::<CodeEditor>().map_or_default(|c| {
        c.files
            .iter()
            .filter(|f| f.dirty())
            .map(|f| f.path.clone())
            .collect()
    });
    for path in dirty {
        save(world, Some(&path));
    }
}

/// 저장하지 않은 내용을 모두 버린다 (마지막으로 저장한 글로 되돌린다).
pub fn discard(world: &mut World) {
    if let Some(code) = world.resource_mut::<CodeEditor>() {
        for file in &mut code.files {
            file.text.clone_from(&file.saved);
        }
    }
}
