//! `rengine package`: 게임을 실행 파일 + 에셋 + 안내문 폴더와 zip으로 묶고, 묶은 것을 헤드리스로 돌려 검사한다.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

/// 묶기 설정.
#[expect(
    clippy::struct_excessive_bools,
    reason = "명령줄 플래그를 그대로 담는다"
)]
pub struct PackageOptions {
    game: String,
    /// 작업 공간의 빌드 폴더 (디버그 묶음이 실행 파일을 가져오는 곳)
    target_dir: PathBuf,
    out: PathBuf,
    assets: PathBuf,
    /// `debug` 또는 `release`
    profile: &'static str,
    zip: bool,
    frames: u64,
    ship: bool,
    pak: bool,
    web: bool,
}

impl PackageOptions {
    /// `[게임] [--out 폴더] [--assets 폴더] [--debug] [--no-zip] [--frames N] [--ship] [--pak] [--web]`.
    ///
    /// # Errors
    /// 옵션 값이 잘못됐거나 게임 패키지를 정하지 못하면.
    pub fn parse(args: &[String]) -> Result<Self> {
        let mut options = Self {
            game: String::new(),
            target_dir: PathBuf::from("target"),
            out: PathBuf::from("target/dist"),
            assets: PathBuf::from("assets"),
            profile: "release",
            zip: true,
            frames: 120,
            ship: false,
            pak: false,
            web: false,
        };
        let mut iter = args.iter();
        while let Some(arg) = iter.next() {
            match arg.as_str() {
                "--out" => options.out = PathBuf::from(iter.next().context("--out 뒤에 폴더")?),
                "--assets" => {
                    options.assets = PathBuf::from(iter.next().context("--assets 뒤에 폴더")?);
                }
                "--debug" => options.profile = "debug",
                "--no-zip" => options.zip = false,
                "--ship" => options.ship = true,
                "--pak" => options.pak = true,
                "--web" => options.web = true,
                "--frames" => {
                    options.frames = iter.next().context("--frames 뒤에 수")?.parse()?;
                }
                flag if flag.starts_with("--") => bail!("알 수 없는 옵션: {flag}"),
                game => game.clone_into(&mut options.game),
            }
        }
        let project = engine_project::CargoProject::discover(&std::env::current_dir()?)?;
        let named = (!options.game.is_empty()).then_some(options.game.as_str());
        let found = project.game(named)?.name.clone();
        options.game = found;
        options.target_dir = project.target_dir;
        Ok(options)
    }
}

fn copy_tree(from: &Path, to: &Path, files: &mut u64, bytes: &mut u64) -> Result<()> {
    std::fs::create_dir_all(to)?;
    let mut entries: Vec<_> = std::fs::read_dir(from)
        .with_context(|| format!("{} 읽기", from.display()))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .collect();
    entries.sort();
    for path in entries {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if name.starts_with('.') {
            continue;
        }
        let target = to.join(name);
        if path.is_dir() {
            copy_tree(&path, &target, files, bytes)?;
        } else {
            *bytes += std::fs::copy(&path, &target)?;
            *files += 1;
        }
    }
    Ok(())
}

const README: &str = "{GAME}

실행: {GAME}{EXE} 를 더블클릭하거나 이 폴더에서 실행합니다.
에셋은 옆의 assets 폴더에서 읽습니다 (텍스트 씬·스크립트라 고쳐서 바로 볼 수 있습니다).
로그·크래시 리포트·저장: 사용자 데이터 폴더의 {GAME}/saved
  (Windows %LOCALAPPDATA%, macOS ~/Library/Application Support, Linux ~/.local/share. 바꾸려면 --data-dir <폴더>)

실행이 안 되거나 화면이 이상하면:
  {GAME}{EXE} --diagnose        실행 환경(운영체제·GPU·드라이버)을 saved/diagnose.txt에 적습니다
  {GAME}{EXE} --gpu dx12        다른 그래픽 백엔드로 실행 (dx12, vulkan, metal, software, 또는 GPU 이름 일부)

rustengine으로 만들었습니다.
";

const WEB_PAGE: &str = r#"<!doctype html>
<html lang="ko">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{GAME}</title>
<style>
html, body { margin: 0; height: 100%; background: #000; overflow: hidden; }
canvas { width: 100%; height: 100%; display: block; outline: none; }
#msg { position: fixed; top: 12px; left: 12px; color: #ccc; font: 14px sans-serif; }
</style>
</head>
<body>
<div id="msg">불러오는 중…</div>
<script type="module">
import init, { start } from './{CRATE}.js';
const msg = document.getElementById('msg');
if (!navigator.gpu) {
  msg.textContent = '이 브라우저는 WebGPU를 지원하지 않습니다 (최신 Chrome·Edge).';
} else {
  await init();
  const pak = new Uint8Array(await (await fetch('assets.pak')).arrayBuffer());
  msg.remove();
  start(pak);
}
</script>
</body>
</html>
"#;

/// 웹 묶음: `<게임>_web` 크레이트를 wasm32로 빌드 → wasm-bindgen → `assets.pak` + `index.html`. 성공하면 `true`.
///
/// # Errors
/// 빌드·wasm-bindgen·묶기에 실패하면.
fn run_web(options: &PackageOptions) -> Result<bool> {
    let game = &options.game;
    let krate = format!("{game}_web");
    let mut build = Command::new("cargo");
    build.args(["build", "-p", &krate, "--target", "wasm32-unknown-unknown"]);
    if options.profile == "release" {
        build.arg("--release");
    }
    if !build.status().context("cargo 실행")?.success() {
        bail!("{krate} 빌드 실패 (wasm32 타깃: rustup target add wasm32-unknown-unknown)");
    }
    let wasm = options
        .target_dir
        .join("wasm32-unknown-unknown")
        .join(options.profile)
        .join(format!("{krate}.wasm"));
    let dir = options.out.join(format!("{game}-web"));
    if dir.exists() {
        std::fs::remove_dir_all(&dir).with_context(|| format!("{} 지우기", dir.display()))?;
    }
    std::fs::create_dir_all(&dir)?;
    let bindgen = Command::new("wasm-bindgen")
        .args(["--target", "web", "--no-typescript", "--out-dir"])
        .arg(&dir)
        .arg(&wasm)
        .status()
        .context("wasm-bindgen 실행 (cargo install wasm-bindgen-cli --version <Cargo.lock의 wasm-bindgen 판>)")?;
    if !bindgen.success() {
        bail!("wasm-bindgen 실패");
    }
    engine_asset::AssetIndex::scan(&options.assets, true).map_err(anyhow::Error::msg)?;
    let (count, pack) = engine_platform::pack::build(&options.assets)
        .with_context(|| format!("{} 묶기", options.assets.display()))?;
    std::fs::write(dir.join("assets.pak"), &pack)?;
    std::fs::write(
        dir.join("index.html"),
        WEB_PAGE.replace("{GAME}", game).replace("{CRATE}", &krate),
    )?;
    let js = std::fs::read_to_string(dir.join(format!("{krate}.js"))).unwrap_or_default();
    let module = std::fs::metadata(dir.join(format!("{krate}_bg.wasm"))).map_or(0, |m| m.len());
    let exports_start = js.contains("export function start");
    println!(
        "{game} (웹): wasm {} KB, 에셋 {count}개 {} KB → {}",
        module / 1024,
        pack.len() / 1024,
        dir.display()
    );
    println!(
        "  검사: start 내보냄 {exports_start}, index.html·assets.pak 있음. 보려면 이 폴더를 웹 서버로 열기 (예: python -m http.server -d {})",
        dir.display()
    );
    Ok(exports_start && module > 0)
}

/// 묶는다. 성공하면 `true`.
///
/// # Errors
/// 빌드·복사·검사·압축에 실패하면.
pub fn run(options: &PackageOptions) -> Result<bool> {
    if options.web {
        return run_web(options);
    }
    let game = &options.game;
    // 출시용 Windows 빌드는 콘솔 창이 뜨지 않게 링크 인자를 주어야 해서 `cargo rustc`로 실행 파일만 따로 빌드한다.
    let windowed = options.ship && cfg!(windows);
    let mut build = Command::new("cargo");
    if windowed {
        build.args(["rustc", "-p", game, "--bin", game]);
    } else {
        build.args(["build", "-p", game]);
    }
    if options.profile == "release" {
        build.arg("--release");
    }
    let target = match (options.ship, options.profile) {
        (true, _) => "target/ship",
        (false, "release") => "target/package",
        _ => "target",
    };
    if options.ship {
        build.args(["--features", "ship"]);
    }
    if target != "target" {
        build.args(["--target-dir", target]);
        hide_build_paths(&mut build);
    }
    if windowed {
        build.arg("--");
        if cfg!(target_env = "msvc") {
            build.args([
                "-C",
                "link-arg=/SUBSYSTEM:WINDOWS",
                "-C",
                "link-arg=/ENTRY:mainCRTStartup",
            ]);
        } else {
            build.args(["-C", "link-arg=-mwindows"]);
        }
    }
    if !build.status().context("cargo 실행")?.success() {
        bail!("{game} 빌드 실패");
    }
    let profile = options.profile;
    let exe_name = format!("{game}{}", std::env::consts::EXE_SUFFIX);
    let from = if target == "target" {
        options.target_dir.clone()
    } else {
        PathBuf::from(target)
    };
    let exe = from.join(profile).join(&exe_name);
    let dir = options.out.join(game);
    if dir.exists() {
        std::fs::remove_dir_all(&dir).with_context(|| format!("{} 지우기", dir.display()))?;
    }
    std::fs::create_dir_all(&dir)?;
    let mut bytes = std::fs::copy(&exe, dir.join(&exe_name))
        .with_context(|| format!("{} 복사", exe.display()))?;
    let mut files = 1;
    if options.pak {
        engine_asset::AssetIndex::scan(&options.assets, true).map_err(anyhow::Error::msg)?;
        let (count, pack) = engine_platform::pack::build(&options.assets)
            .with_context(|| format!("{} 묶기", options.assets.display()))?;
        bytes += pack.len() as u64;
        files += count as u64;
        std::fs::write(dir.join("assets.pak"), pack)?;
    } else {
        copy_tree(&options.assets, &dir.join("assets"), &mut files, &mut bytes)?;
    }
    let readme = README
        .replace("{GAME}", game)
        .replace("{EXE}", std::env::consts::EXE_SUFFIX);
    std::fs::write(dir.join("README.txt"), readme)?;

    let check = check(&dir, &exe_name, options.frames)?;
    println!(
        "{game}: 파일 {files}개, {} KB → {}",
        bytes / 1024,
        dir.display()
    );
    println!(
        "  검사: 헤드리스 {}프레임, 종료 코드 {}, 오류 로그 {}줄",
        options.frames, check.0, check.1
    );
    if check.0 != 0 || check.1 > 0 {
        for line in &check.2 {
            println!("    {line}");
        }
        return Ok(false);
    }
    if options.zip {
        let zip = zip(&options.out, game)?;
        println!("  zip: {}", zip.display());
    }
    Ok(true)
}

/// 배포용 빌드 설정: 빌드한 컴퓨터의 경로(작업 폴더, 사용자 홈 아래 cargo 폴더)를 실행 파일에 남기지 않고,
/// Windows에서는 C 런타임을 실행 파일에 넣어 재배포 패키지가 없는 컴퓨터에서도 실행되게 한다.
fn hide_build_paths(build: &mut Command) {
    let mut rust = std::env::var("RUSTFLAGS").unwrap_or_default();
    if cfg!(all(windows, target_env = "msvc")) {
        rust.push_str(" -C target-feature=+crt-static");
    }
    let mut native = Vec::new();
    let cargo_home = std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .or_else(|| std::env::var_os("HOME"))
                .map(|home| PathBuf::from(home).join(".cargo"))
        });
    let roots = [(std::env::current_dir().ok(), "."), (cargo_home, "cargo")];
    for (from, to) in roots {
        let Some(from) = from else { continue };
        let from = from.display().to_string();
        rust = format!("{rust} --remap-path-prefix={from}={to}");
        native.push(if cfg!(windows) {
            format!("/d1trimfile:{from}\\")
        } else {
            format!("-ffile-prefix-map={from}={to}")
        });
    }
    build.env("RUSTFLAGS", rust.trim());
    for name in ["CFLAGS", "CXXFLAGS"] {
        let mut flags = std::env::var(name).unwrap_or_default();
        for flag in &native {
            flags.push(' ');
            flags.push_str(flag);
        }
        build.env(name, flags.trim());
    }
}

/// 묶음 폴더에서 헤드리스로 돌린다 → (종료 코드, 오류 줄 수, 오류 줄).
fn check(dir: &Path, exe_name: &str, frames: u64) -> Result<(i32, usize, Vec<String>)> {
    let relative = Path::new("saved").join("check-logs");
    let logs = dir.join(&relative);
    let status = Command::new(dir.join(exe_name))
        .args(["--headless", "--frames", &frames.to_string()])
        .arg("--log-dir")
        .arg(&relative)
        .arg("--crash-dir")
        .arg(&relative)
        .args(["--data-dir", "."])
        .current_dir(dir)
        .output()
        .context("묶은 게임 실행")?;
    let mut errors = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&logs) {
        for entry in entries.filter_map(Result::ok) {
            let text = std::fs::read_to_string(entry.path()).unwrap_or_default();
            errors.extend(
                text.lines()
                    .filter(|l| l.contains("\"level\":\"ERROR\""))
                    .map(str::to_owned),
            );
        }
    }
    std::fs::remove_dir_all(dir.join("saved")).ok();
    Ok((status.status.code().unwrap_or(-1), errors.len(), errors))
}

fn zip(out: &Path, game: &str) -> Result<PathBuf> {
    let name = format!("{game}-{}.zip", std::env::consts::OS);
    let path = out.join(&name);
    if path.exists() {
        std::fs::remove_file(&path)?;
    }
    let status = if std::env::consts::OS == "windows" {
        Command::new("tar")
            .args(["-a", "-c", "-f", &name, game])
            .current_dir(out)
            .status()
    } else {
        Command::new("zip")
            .args(["-qr", &name, game])
            .current_dir(out)
            .status()
    }
    .context("압축 도구 실행 (Windows tar / zip)")?;
    if !status.success() {
        bail!("압축 실패");
    }
    Ok(path)
}
