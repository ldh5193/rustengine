//! 코딩 표준 정책 검사 — clippy가 모르는 저장소 규칙.
//!
//! | 규칙 | 근거 |
//! |---|---|
//! | `unsafe` 허용은 `xtask/unsafe_allowlist.txt`의 크레이트만 | 코딩 표준 §5 |
//! | `std::fs`, `std::thread::spawn`, 플랫폼 `cfg`는 `engine_platform`만 (proc-macro 크레이트 제외) | §10, 설계 §4.11 |
//! | `wgpu` 의존성은 `engine_render`만 | 설계 §4.11 (RHI 경계) |

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

const PLATFORM_CRATE: &str = "engine_platform";
const RENDER_CRATE: &str = "engine_render";

struct Rule {
    pattern: &'static str,
    message: &'static str,
}

const PLATFORM_ONLY: &[Rule] = &[
    Rule {
        pattern: "std::fs",
        message: "파일 접근은 engine_platform(또는 M4의 AssetReader)을 거쳐야 합니다",
    },
    // `engine_platform::thread::spawn_named(`는 허용 — 직접 생성(`thread::spawn(`, `Builder`)만 막는다.
    Rule {
        pattern: "thread::spawn(",
        message: "스레드 생성은 engine_platform::thread::spawn_named(병렬 작업은 engine_platform::jobs)를 거쳐야 합니다",
    },
    Rule {
        pattern: "thread::Builder",
        message: "스레드 생성은 engine_platform::thread::spawn_named(병렬 작업은 engine_platform::jobs)를 거쳐야 합니다",
    },
    // 게임 네트워크 소켓 (M8). 개발 도구용 TCP(원격 제어)는 대상이 아니다.
    Rule {
        pattern: "UdpSocket",
        message: "UDP 소켓은 engine_platform을 거쳐야 합니다 (engine_net은 Socket 트레이트로 받는다)",
    },
    Rule {
        pattern: "cfg(target_os",
        message: "플랫폼 분기는 engine_platform에만 둡니다",
    },
    Rule {
        pattern: "cfg(windows)",
        message: "플랫폼 분기는 engine_platform에만 둡니다",
    },
    Rule {
        pattern: "cfg(unix)",
        message: "플랫폼 분기는 engine_platform에만 둡니다",
    },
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
        // proc-macro 크레이트는 컴파일 시점 도구라 런타임 플랫폼 규칙(파일·스레드·cfg) 대상이 아니다.
        let compile_time_only = manifest
            .lines()
            .any(|l| l.replace(' ', "") == "proc-macro=true");
        if name != RENDER_CRATE && manifest.lines().any(|l| l.trim_start().starts_with("wgpu")) {
            violations.push(format!(
                "{name}/Cargo.toml: wgpu 의존성은 {RENDER_CRATE}만 가질 수 있습니다"
            ));
        }

        for file in rust_files(&crate_dir.join("src"))? {
            let text = std::fs::read_to_string(&file)?;
            for (index, line) in text.lines().enumerate() {
                let location = format!("{}:{}", display(root, &file), index + 1);
                let code = line.split("//").next().unwrap_or_default();
                if code.contains("allow(unsafe_code)") && !allowlist.contains(&name) {
                    violations.push(format!(
                        "{location}: {name}은 unsafe 허용 목록(xtask/unsafe_allowlist.txt)에 없습니다"
                    ));
                }
                if name != PLATFORM_CRATE && !compile_time_only {
                    for rule in PLATFORM_ONLY {
                        if code.contains(rule.pattern) {
                            violations
                                .push(format!("{location}: `{}` — {}", rule.pattern, rule.message));
                        }
                    }
                }
            }
        }
    }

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

fn rust_files(dir: &Path) -> Result<Vec<PathBuf>> {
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
