//! The release build without the builder's folders in it.
//!
//! rustc writes the path of every source file that can panic into the
//! executable, and those of the dependencies lie in the home folder of who
//! builds (`C:\Users\<name>\.cargo\registry\…`): a program given to others
//! would carry that name. The paths are remapped to neutral ones, and the
//! finished executables are searched for what is left. The folders are read
//! from the environment, so no name is written down here either.
//!
//! (Cargo's `trim-paths` profile option does this, but is not stable yet.)

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail, ensure};

use crate::licences;

const PROGRAMS: [&str; 2] = ["cam-workshop.exe", "cam-cli.exe"];

pub fn build(root: &Path) -> Result<()> {
    let home = std::env::home_dir().context("no home folder")?;
    let folder = |name: &str, default: &str| {
        std::env::var_os(name).map_or_else(|| home.join(default), PathBuf::from)
    };
    // The last matching prefix wins: from the widest to the narrowest.
    let prefixes = [
        (home.clone(), "~"),
        (folder("RUSTUP_HOME", ".rustup"), "rustup"),
        (folder("CARGO_HOME", ".cargo"), "cargo"),
        (root.to_path_buf(), "cam-workshop"),
    ];
    let flags: Vec<String> = prefixes
        .iter()
        .map(|(path, name)| format!("--remap-path-prefix={}={name}", path.display()))
        .collect();

    let status = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
        .args(["build", "--release", "-p", "cam-app", "-p", "cam-cli"])
        .current_dir(root)
        // Separated by 0x1f, so folders may hold spaces.
        .env("CARGO_ENCODED_RUSTFLAGS", flags.join("\x1f"))
        .status()
        .context("cannot run cargo")?;
    ensure!(status.success(), "the build failed");

    let user = home
        .file_name()
        .map_or_default(|n| n.to_string_lossy().into_owned());
    let folders = [
        home.display().to_string(),
        home.display().to_string().replace('\\', "/"),
        format!(r"Users\{user}"),
        format!("Users/{user}"),
    ];
    for program in PROGRAMS {
        let path = root.join("target/release").join(program);
        let bytes = std::fs::read(&path).with_context(|| path.display().to_string())?;
        let left: usize = folders.iter().map(|f| count(&bytes, f)).sum();
        if left > 0 {
            bail!("{program} still names the home folder ({left} times)");
        }
        println!(
            "{} · {:.1} MB · no home folder in it",
            path.display(),
            f64::from(u32::try_from(bytes.len())?) / 1e6
        );
    }
    licences::write(root, &root.join("target/release/THIRD-PARTY-LICENSES.txt"))
}

/// How often `text` occurs in `bytes`, as UTF-8 or UTF-16, ignoring case.
fn count(bytes: &[u8], text: &str) -> usize {
    let narrow = text.as_bytes().to_vec();
    let wide: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    [narrow, wide]
        .iter()
        .filter(|needle| !needle.is_empty())
        .map(|needle| {
            bytes
                .windows(needle.len())
                .filter(|w| w.eq_ignore_ascii_case(needle))
                .count()
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::count;

    #[test]
    fn finds_both_encodings() {
        let mut bytes = br"..C:\Users\Someone\.cargo..c:\users\someone\x".to_vec();
        bytes.extend(
            r"C:\Users\Someone"
                .encode_utf16()
                .flat_map(u16::to_le_bytes),
        );
        assert_eq!(count(&bytes, r"C:\Users\Someone"), 3);
        assert_eq!(count(&bytes, r"C:\Users\Other"), 0);
        assert_eq!(count(&bytes, ""), 0);
    }
}
