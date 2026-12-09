//! 코딩 표준 정책 검사: clippy가 모르는 저장소 규칙 (unsafe 허용 목록, 플랫폼·wgpu 경계, 크레이트 계층, UTF-8, 에이전트 설정).

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

const PLATFORM_CRATE: &str = "engine_platform";
const RENDER_CRATE: &str = "engine_render";

const FS_MESSAGE: &str = "파일 접근은 engine_platform(또는 M4의 AssetReader)을 거쳐야 합니다";
const THREAD_MESSAGE: &str = "스레드 생성은 engine_platform::thread::spawn_named(병렬 작업은 engine_platform::jobs)를 거쳐야 합니다";
const UDP_MESSAGE: &str =
    "UDP 소켓은 engine_platform을 거쳐야 합니다 (engine_net은 Socket 트레이트로 받는다)";
const CFG_MESSAGE: &str = "플랫폼 분기는 engine_platform에만 둡니다";

const PLATFORM_CFG: &[&str] = &[
    "windows",
    "unix",
    "target_os",
    "target_family",
    "target_vendor",
    "target_env",
];

pub fn check(root: &Path) -> Result<()> {
    let allowlist = read_allowlist(root)?;
    let mut violations = Vec::new();

    for crate_dir in crate_dirs(root)? {
        let name = crate_dir
            .file_name()
            .and_then(|n| n.to_str())
            .context("크레이트 이름")?
            .to_owned();

        let manifest = std::fs::read_to_string(crate_dir.join("Cargo.toml"))?;
        let compile_time_only = manifest
            .lines()
            .any(|l| l.replace(' ', "") == "proc-macro=true");
        if name != RENDER_CRATE && manifest_uses_wgpu(&manifest) {
            violations.push(format!(
                "{name}/Cargo.toml: wgpu 의존성은 {RENDER_CRATE}만 가질 수 있습니다"
            ));
        }

        let rules = Rules {
            unsafe_allowed: allowlist.contains(&name),
            platform: name != PLATFORM_CRATE && !compile_time_only,
        };
        for file in rust_files(&crate_dir.join("src"))? {
            let text = std::fs::read_to_string(&file)?;
            for (line, message) in scan(&text, rules) {
                violations.push(format!("{}:{line}: {message}", display(root, &file)));
            }
        }
    }
    violations.extend(crate::layers::violations(root, &crate_dirs(root)?)?);
    violations.extend(encoding_violations(root)?);
    violations.extend(agent_config_violations(root));

    if violations.is_empty() {
        println!("    정책 위반 없음");
        Ok(())
    } else {
        for v in &violations {
            eprintln!("    {v}");
        }
        bail!("정책 위반 {}건", violations.len())
    }
}

const AGENT_POINTERS: &[&str] = &["CLAUDE.md", "GEMINI.md", ".github/copilot-instructions.md"];

const MCP_CONFIGS: &[&str] = &[
    ".mcp.json",
    ".cursor/mcp.json",
    ".vscode/mcp.json",
    ".gemini/settings.json",
];

fn pointer_problem(text: &str) -> Option<&'static str> {
    if !text.contains("AGENTS.md") {
        return Some("AGENTS.md를 가리키지 않습니다");
    }
    if text.lines().count() > 15 {
        return Some("규칙은 AGENTS.md에만 적습니다 (안내 파일은 15줄 이하로 가리키기만)");
    }
    None
}

fn agent_config_violations(root: &Path) -> Vec<String> {
    let mut violations = Vec::new();
    for name in AGENT_POINTERS {
        match std::fs::read_to_string(root.join(name)) {
            Ok(text) => {
                if let Some(message) = pointer_problem(&text) {
                    violations.push(format!("{name}: {message}"));
                }
            }
            Err(_) => violations.push(format!("{name}: 없습니다 (AGENTS.md를 가리키는 안내 파일)")),
        }
    }
    for name in MCP_CONFIGS {
        match std::fs::read_to_string(root.join(name)) {
            Ok(text) if text.contains("engine_mcp") => {}
            Ok(_) => violations.push(format!("{name}: engine_mcp를 띄우지 않습니다")),
            Err(_) => violations.push(format!("{name}: 없습니다 (engine_mcp MCP 설정)")),
        }
    }
    violations
}

const BINARY_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "ogg", "wav", "glb", "bin", "ico", "ttf", "otf",
];

fn encoding_violations(root: &Path) -> Result<Vec<String>> {
    let output = std::process::Command::new("git")
        .args(["ls-files", "-z"])
        .current_dir(root)
        .output()
        .context("git ls-files 실행 실패")?;
    if !output.status.success() {
        bail!(
            "git ls-files 실패: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let mut violations = Vec::new();
    for name in output.stdout.split(|b| *b == 0).filter(|n| !n.is_empty()) {
        let name = String::from_utf8_lossy(name).into_owned();
        let binary = Path::new(&name)
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| BINARY_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()));
        if binary {
            continue;
        }
        let Ok(bytes) = std::fs::read(root.join(&name)) else {
            continue;
        };
        if let Some(message) = encoding_problem(&bytes) {
            violations.push(format!("{name}: {message}"));
        }
    }
    Ok(violations)
}

fn encoding_problem(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return Some("UTF-8 BOM이 있습니다 (BOM 없는 UTF-8로 저장)");
    }
    if std::str::from_utf8(bytes).is_err() {
        return Some("UTF-8이 아닙니다 (CP949 등) — UTF-8로 다시 저장");
    }
    None
}

#[derive(Clone, Copy)]
struct Rules {
    unsafe_allowed: bool,
    platform: bool,
}

fn manifest_uses_wgpu(manifest: &str) -> bool {
    let mut table = String::new();
    for line in manifest.lines() {
        let line = compact(line.split('#').next().unwrap_or_default());
        if let Some(header) = line.strip_prefix('[') {
            header
                .trim_matches(|c| c == '[' || c == ']')
                .clone_into(&mut table);
            let last = table.rsplit('.').next().unwrap_or_default();
            if table.contains("dependencies.") && last.trim_matches('"').starts_with("wgpu") {
                return true;
            }
            continue;
        }
        let deps = table.ends_with("dependencies") || table.contains("dependencies.");
        let key = line.trim_start_matches('"');
        if deps && (key.starts_with("wgpu") || line.contains("package=\"wgpu")) {
            return true;
        }
    }
    false
}

fn scan(text: &str, rules: Rules) -> Vec<(usize, String)> {
    let code: String = text
        .lines()
        .map(|l| l.split("//").next().unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n");
    let line_of = |offset: usize| code[..offset].matches('\n').count() + 1;
    let mut out = Vec::new();

    for (start, _) in code.match_indices('#') {
        let rest = &code[start + 1..];
        let rest = rest.strip_prefix('!').unwrap_or(rest);
        if !rest.starts_with('[') {
            continue;
        }
        let Some(inner) = balanced(rest, '[', ']') else {
            continue;
        };
        let attr = compact(&strip_strings(inner));
        let is_lint = attr.starts_with("allow(") || attr.starts_with("expect(");
        if is_lint && !rules.unsafe_allowed && idents(&attr).any(|t| t == "unsafe_code") {
            out.push((
                line_of(start),
                "unsafe 허용은 허용 목록(xtask/unsafe_allowlist.txt)의 크레이트만 할 수 있습니다"
                    .to_owned(),
            ));
        }
        let is_cfg = attr.starts_with("cfg(") || attr.starts_with("cfg_attr(");
        if rules.platform && is_cfg && has_platform_cfg(&attr) {
            out.push((line_of(start), format!("`#[{attr}]` — {CFG_MESSAGE}")));
        }
    }
    if !rules.platform {
        return out;
    }

    for (start, _) in code.match_indices("cfg!") {
        let rest = code[start + 4..].trim_start();
        if let Some(inner) = balanced(rest, '(', ')')
            && has_platform_cfg(&strip_strings(inner))
        {
            out.push((
                line_of(start),
                format!("`cfg!({})` — {CFG_MESSAGE}", compact(inner)),
            ));
        }
    }

    for (start, _) in code.match_indices("std::{") {
        let Some(inner) = balanced(&code[start + 5..], '{', '}') else {
            continue;
        };
        for item in split_top_level(inner) {
            let item = item.trim();
            let (head, tail) = item
                .split_once(|c: char| !is_ident_char(c))
                .map_or((item, ""), |(h, _)| (h, &item[h.len()..]));
            let tail = tail.trim_start();
            if head == "fs" {
                out.push((line_of(start), format!("`std::{{fs}}` — {FS_MESSAGE}")));
            } else if head == "thread"
                && (!tail.starts_with("::") || idents(tail).any(|t| t == "spawn" || t == "Builder"))
            {
                out.push((
                    line_of(start),
                    format!("`std::{{{item}}}` — {THREAD_MESSAGE}"),
                ));
            }
        }
    }
    for (start, _) in code.match_indices("thread::{") {
        if let Some(inner) = balanced(&code[start + 8..], '{', '}')
            && idents(inner).any(|t| t == "spawn" || t == "Builder")
        {
            out.push((
                line_of(start),
                format!("`thread::{{..}}` — {THREAD_MESSAGE}"),
            ));
        }
    }

    for (index, line) in code.lines().enumerate() {
        let line = compact(line);
        if line.contains("std::fs") {
            out.push((index + 1, format!("`std::fs` — {FS_MESSAGE}")));
        }
        // `spawn_named`는 허용하고 직접 생성만 막는다.
        let spawn = line.match_indices("thread::spawn").any(|(at, m)| {
            !line[at + m.len()..]
                .chars()
                .next()
                .is_some_and(is_ident_char)
        });
        if spawn || line.contains("thread::Builder") {
            out.push((index + 1, format!("스레드 직접 생성 — {THREAD_MESSAGE}")));
        }
        if line.contains("UdpSocket") {
            out.push((index + 1, format!("`UdpSocket` — {UDP_MESSAGE}")));
        }
    }
    out.sort();
    out.dedup();
    out
}

/// 짝이 맞는 괄호의 안쪽 (문자열 안의 괄호는 세지 않는다).
fn balanced(text: &str, open: char, close: char) -> Option<&str> {
    let mut chars = text.char_indices();
    if chars.next()?.1 != open {
        return None;
    }
    let mut depth = 1usize;
    let mut in_string = false;
    let mut escaped = false;
    for (at, c) in chars {
        if in_string {
            match c {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => in_string = false,
                _ => {}
            }
        } else if c == '"' {
            in_string = true;
        } else if c == open {
            depth += 1;
        } else if c == close {
            depth -= 1;
            if depth == 0 {
                return Some(&text[open.len_utf8()..at]);
            }
        }
    }
    None
}

fn strip_strings(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_string = false;
    let mut escaped = false;
    for c in text.chars() {
        if in_string {
            match c {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => {
                    in_string = false;
                    out.push('"');
                }
                _ => {}
            }
        } else {
            if c == '"' {
                in_string = true;
            }
            out.push(c);
        }
    }
    out
}

fn compact(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn idents(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !is_ident_char(c))
        .filter(|t| !t.is_empty())
}

fn has_platform_cfg(text: &str) -> bool {
    idents(text).any(|t| PLATFORM_CFG.contains(&t))
}

fn split_top_level(text: &str) -> Vec<&str> {
    let mut items = Vec::new();
    let mut depth = 0i32;
    let mut from = 0;
    for (at, c) in text.char_indices() {
        match c {
            '{' | '(' => depth += 1,
            '}' | ')' => depth -= 1,
            ',' if depth == 0 => {
                items.push(&text[from..at]);
                from = at + 1;
            }
            _ => {}
        }
    }
    items.push(&text[from..]);
    items.into_iter().filter(|i| !i.trim().is_empty()).collect()
}

fn read_allowlist(root: &Path) -> Result<Vec<String>> {
    let text = std::fs::read_to_string(root.join("xtask").join("unsafe_allowlist.txt"))
        .context("xtask/unsafe_allowlist.txt 읽기 실패")?;
    Ok(text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_owned)
        .collect())
}

fn crate_dirs(root: &Path) -> Result<Vec<PathBuf>> {
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(root.join("crates"))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.join("Cargo.toml").exists())
        .collect();
    dirs.sort();
    Ok(dirs)
}

pub(crate) fn rust_files(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    if !dir.exists() {
        return Ok(out);
    }
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            out.extend(rust_files(&path)?);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
    out.sort();
    Ok(out)
}

fn display(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .display()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::{Rules, manifest_uses_wgpu, scan};

    const NONE: [usize; 0] = [];

    const GAME: Rules = Rules {
        unsafe_allowed: false,
        platform: true,
    };

    fn lines(text: &str) -> Vec<usize> {
        let mut lines: Vec<usize> = scan(text, GAME).into_iter().map(|(l, _)| l).collect();
        lines.dedup();
        lines
    }

    #[test]
    fn unsafe_lint_exceptions_need_allowlist() {
        assert_eq!(lines("#![expect(unsafe_code, reason = \"x\")]"), [1]);
        assert_eq!(
            lines("fn a() {}\n#![expect(\n    unsafe_code,\n    reason = \"x\"\n)]"),
            [2]
        );
        assert_eq!(lines("#[allow(clippy::x, unsafe_code)]"), [1]);
        assert_eq!(lines("#![forbid(unsafe_code)]"), NONE);
        assert_eq!(
            lines("#[expect(clippy::x, reason = \"unsafe_code 아님\")]"),
            NONE
        );
        let allowed = Rules {
            unsafe_allowed: true,
            platform: true,
        };
        assert_eq!(
            scan("#![expect(unsafe_code, reason = \"x\")]", allowed).len(),
            0
        );
    }

    #[test]
    fn std_fs_and_thread_imports() {
        assert_eq!(lines("use std::{fs, io};"), [1]);
        assert_eq!(lines("use std::{\n    io,\n    fs::File,\n};"), [1]);
        assert_eq!(lines("use std::{thread, time};"), [1]);
        assert_eq!(lines("use std::{sync::Arc, thread::Builder};"), [1]);
        assert_eq!(lines("use std::thread::{sleep, spawn};"), [1]);
        assert_eq!(lines("use std::thread::spawn;"), [1]);
        assert_eq!(lines("let b = std::thread::Builder::new();"), [1]);
        assert_eq!(lines("std::fs::read(p);"), [1]);
        assert_eq!(lines("use std::{io, sync::Arc, time::Duration};"), NONE);
        assert_eq!(lines("use std::{thread::sleep, time};"), NONE);
        assert_eq!(lines("std::thread::sleep(d);"), NONE);
        assert_eq!(
            lines("engine_platform::thread::spawn_named(\"a\", f);"),
            NONE
        );
        assert_eq!(lines("// std::fs 는 주석"), NONE);
    }

    #[test]
    fn platform_cfgs_in_any_form() {
        for text in [
            "#[cfg(windows)]",
            "#[cfg(not(windows))]",
            "#[cfg(any(unix, target_os = \"wasi\"))]",
            "#[cfg_attr(windows, path = \"a.rs\")]",
            "#[cfg(all(feature = \"x\", target_family = \"unix\"))]",
            "#![cfg(target_os = \"linux\")]",
            "if cfg!(windows) {}",
            "#[cfg(\n    not(unix)\n)]",
        ] {
            assert_eq!(lines(text), [1], "{text}");
        }
        assert_eq!(lines("#[cfg(test)]"), NONE);
        assert_eq!(lines("#[cfg(feature = \"windows\")]"), NONE);
        assert_eq!(lines("if cfg!(feature = \"window\") {}"), NONE);
        assert_eq!(
            lines("#[expect(clippy::x, reason = \"windows에서\")]"),
            NONE
        );
        let platform = Rules {
            unsafe_allowed: false,
            platform: false,
        };
        assert_eq!(scan("#[cfg(windows)]\nuse std::fs;", platform).len(), 0);
    }

    #[test]
    fn wgpu_dependency_in_any_form() {
        assert!(manifest_uses_wgpu("[dependencies]\nwgpu = \"25\""));
        assert!(manifest_uses_wgpu("[dependencies]\nwgpu.workspace = true"));
        assert!(manifest_uses_wgpu("[dependencies.wgpu]\nversion = \"25\""));
        assert!(manifest_uses_wgpu(
            "[target.'cfg(windows)'.dependencies.wgpu]\nworkspace = true"
        ));
        assert!(manifest_uses_wgpu(
            "[dependencies]\ngpu = { package = \"wgpu\", version = \"25\" }"
        ));
        assert!(!manifest_uses_wgpu(
            "[dependencies]\nengine_render = { path = \"../engine_render\" }\n# wgpu는 여기 없음"
        ));
        assert!(!manifest_uses_wgpu("[features]\nwgpu-trace = []"));
    }

    #[test]
    fn agent_pointer_must_point_and_stay_short() {
        assert!(
            super::pointer_problem(
                "@AGENTS.md
"
            )
            .is_none()
        );
        assert!(
            super::pointer_problem(
                "규칙: 테스트를 돌린다
"
            )
            .is_some()
        );
        let long = format!(
            "AGENTS.md
{}",
            "규칙
"
            .repeat(20)
        );
        assert!(super::pointer_problem(&long).is_some());
    }

    #[test]
    fn encoding_rejects_bom_and_cp949() {
        assert_eq!(super::encoding_problem("한글 주석".as_bytes()), None);
        assert!(super::encoding_problem(b"\xEF\xBB\xBFfn main() {}").is_some());
        assert!(super::encoding_problem(&[0xC7, 0xD1, 0xB1, 0xDB]).is_some());
    }
}
