//! The licences of the libraries in the two programs, in one text file.
//!
//! Most of them ask that their text goes along with the program. The list comes
//! from `cargo metadata`, the texts from the sources of the libraries.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, ensure};
use serde_json::Value;

const PROGRAMS: [&str; 2] = ["cam-app", "cam-cli"];
const TARGET: &str = "x86_64-pc-windows-msvc";

struct Library {
    /// `name version (licence) repository`.
    title: String,
    folder: PathBuf,
}

pub fn write(root: &Path, to: &Path) -> Result<()> {
    let output = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
        .args([
            "metadata",
            "--format-version=1",
            "--filter-platform",
            TARGET,
        ])
        .current_dir(root)
        .output()
        .context("cannot run cargo metadata")?;
    ensure!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let libraries = libraries(&serde_json::from_slice(&output.stdout)?)?;

    // Many libraries share one text, down to the last character.
    let mut texts: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    let mut without = Vec::new();
    for library in &libraries {
        let found = licence_texts(&library.folder)?;
        if found.is_empty() {
            without.push(library.title.as_str());
        }
        for text in found {
            texts.entry(text).or_default().push(&library.title);
        }
    }

    let mut out = String::from("CAM-workshop is built with these libraries.\n\n");
    for library in &libraries {
        let _ = writeln!(out, "  {}", library.title);
    }
    if !without.is_empty() {
        out.push_str("\nPublished without a text of the licence they name:\n\n");
        for title in &without {
            let _ = writeln!(out, "  {title}");
        }
    }
    for (text, of) in &texts {
        let _ = write!(out, "\n{}\n", "=".repeat(78));
        for title in of {
            let _ = writeln!(out, "{title}");
        }
        let _ = write!(out, "{}\n\n{text}\n", "-".repeat(78));
    }
    std::fs::write(to, out).with_context(|| to.display().to_string())?;
    println!(
        "{} · {} libraries, {} without a text",
        to.display(),
        libraries.len(),
        without.len()
    );
    Ok(())
}

/// What is linked into the programs: their dependencies and those of these,
/// without what only builds or tests them, and without our own crates.
fn libraries(metadata: &Value) -> Result<Vec<Library>> {
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let packages: BTreeMap<String, Value> = list(&metadata["packages"])
        .into_iter()
        .map(|p| (text(&p["id"]), p))
        .collect();
    let nodes: BTreeMap<String, Value> = list(&metadata["resolve"]["nodes"])
        .into_iter()
        .map(|n| (text(&n["id"]), n))
        .collect();
    let own: BTreeSet<String> = list(&metadata["workspace_members"])
        .iter()
        .map(text)
        .collect();

    let mut waiting: Vec<String> = own
        .iter()
        .filter(|id| {
            packages
                .get(*id)
                .is_some_and(|p| PROGRAMS.contains(&text(&p["name"]).as_str()))
        })
        .cloned()
        .collect();
    ensure!(waiting.len() == PROGRAMS.len(), "the programs are not here");
    let mut seen = BTreeSet::new();
    while let Some(id) = waiting.pop() {
        for dependency in list(&nodes.get(&id).context("a crate that is not resolved")?["deps"]) {
            // A dependency of the program itself has no kind.
            let linked = list(&dependency["dep_kinds"])
                .iter()
                .any(|k| k["kind"].is_null());
            if linked {
                waiting.push(text(&dependency["pkg"]));
            }
        }
        waiting.retain(|id| !seen.contains(id));
        seen.insert(id);
    }

    let mut libraries = Vec::new();
    for package in seen.difference(&own).filter_map(|id| packages.get(id)) {
        let field = |name: &str| text(&package[name]);
        libraries.push(Library {
            title: format!(
                "{} {} ({}) {}",
                field("name"),
                field("version"),
                package["license"].as_str().unwrap_or("see its text"),
                field("repository")
            )
            .trim_end()
            .to_string(),
            folder: Path::new(&field("manifest_path"))
                .parent()
                .context("a manifest without a folder")?
                .to_path_buf(),
        });
    }
    libraries.sort_by(|a, b| a.title.cmp(&b.title));
    Ok(libraries)
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_string()
}

/// The licence and notice files next to the manifest of a library.
fn licence_texts(folder: &Path) -> Result<Vec<String>> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(folder)
        .with_context(|| folder.display().to_string())?
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            path.is_file() && is_licence(&name)
        })
        .collect();
    files.sort();
    files
        .iter()
        .map(|path| {
            let bytes = std::fs::read(path).with_context(|| path.display().to_string())?;
            let text = String::from_utf8_lossy(&bytes).replace("\r\n", "\n");
            Ok(text.trim().to_string())
        })
        .filter(|text| !matches!(text, Ok(t) if t.is_empty()))
        .collect()
}

fn is_licence(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    ["license", "licence", "copying", "notice", "unlicense"]
        .iter()
        .any(|start| name.starts_with(start))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{is_licence, libraries};

    #[test]
    fn licence_files_by_name() {
        for name in ["LICENSE", "LICENSE-MIT", "Licence.md", "COPYING", "NOTICE"] {
            assert!(is_licence(name), "{name}");
        }
        assert!(!is_licence("README.md"));
    }

    #[test]
    fn only_what_is_linked_is_listed() {
        let package = |name: &str| {
            json!({ "id": name, "name": name, "version": "1.0.0", "license": "MIT",
                    "repository": null, "manifest_path": format!("/src/{name}/Cargo.toml") })
        };
        let node = |id: &str, deps: &[(&str, Option<&str>)]| {
            let deps: Vec<_> = deps
                .iter()
                .map(|(pkg, kind)| json!({ "pkg": pkg, "dep_kinds": [{ "kind": kind }] }))
                .collect();
            json!({ "id": id, "deps": deps })
        };
        let packages = [
            "cam-app", "cam-cli", "cam-core", "used", "deep", "build", "test",
        ]
        .map(package);
        let metadata = json!({
            "packages": packages,
            "workspace_members": ["cam-app", "cam-cli", "cam-core"],
            "resolve": { "nodes": [
                node("cam-app", &[("cam-core", None), ("build", Some("build"))]),
                node("cam-cli", &[("cam-core", None), ("test", Some("dev"))]),
                node("cam-core", &[("used", None)]),
                node("used", &[("deep", None)]),
                node("deep", &[("used", None)]),
                node("build", &[]),
                node("test", &[]),
            ] },
        });
        let titles: Vec<String> = libraries(&metadata)
            .unwrap()
            .into_iter()
            .map(|l| l.title)
            .collect();
        assert_eq!(titles, ["deep 1.0.0 (MIT)", "used 1.0.0 (MIT)"]);
    }
}
