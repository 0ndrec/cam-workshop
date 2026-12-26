//! Development tasks: `cargo xtask <task>`.
//!
//! - `icon [--preview <png>]` — renders the SVG masters in `assets/` into
//!   `assets/icon.ico` (embedded in `cam-workshop.exe` by `cam-app/build.rs`)
//!   and optionally a preview sheet on light and dark backgrounds.
//! - `tool-icons <png>` — draws the tool-type icons of `assets/tools/` at
//!   16 px (magnified) and 48 px on light and dark backgrounds.
//! - `release` - builds `cam-workshop.exe` and `cam-cli.exe` without the
//!   builder's home folder in them, and the licences of what is in them.

mod icon;
mod licences;
mod release;
mod tool_icons;

use std::path::{Path, PathBuf};

use anyhow::{Result, bail};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask lives in the repository root")
        .to_path_buf()
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("icon") => {
            let preview = match args.get(1).map(String::as_str) {
                Some("--preview") => Some(PathBuf::from(
                    args.get(2)
                        .ok_or_else(|| anyhow::anyhow!("--preview needs a file"))?,
                )),
                Some(other) => bail!("unknown option {other}"),
                None => None,
            };
            icon::build(&repo_root(), preview.as_deref())
        }
        Some("tool-icons") => {
            let out = args
                .get(1)
                .ok_or_else(|| anyhow::anyhow!("tool-icons needs a file"))?;
            tool_icons::preview(&repo_root(), Path::new(out))
        }
        Some("release") => release::build(&repo_root()),
        _ => bail!(
            "usage: cargo xtask icon [--preview <file.png>] | tool-icons <file.png> | release"
        ),
    }
}
