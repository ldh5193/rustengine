//! `cargo xtask dist`: 데모 게임을 릴리스로 묶어 `target/dist`에 zip을 만든다. 올리지는 않는다.

use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::mcp_smoke::exe;

/// 묶는 데모 게임.
pub const GAMES: [&str; 5] = ["dodge", "swarm", "tiles", "lantern", "shrine"];

pub fn run(root: &Path) -> Result<()> {
    crate::cargo(root, &["build", "--quiet", "-p", "engine_cli"])?;
    for game in GAMES {
        let status = Command::new(exe(root, "rengine"))
            .args(["package", game, "--out", "target/dist"])
            .current_dir(root)
            .status()
            .with_context(|| format!("{game} 묶기"))?;
        if !status.success() {
            bail!("{game} 묶기 실패");
        }
    }
    println!("묶음: target/dist/*.zip");
    println!(
        "공개하려면 (사용자 승인 후): gh release create <태그> target/dist/*.zip --title <제목> --notes <설명>"
    );
    Ok(())
}
