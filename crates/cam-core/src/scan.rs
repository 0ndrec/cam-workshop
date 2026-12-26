//! Discovery of projects under root folders, and parallel extraction.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use rayon::prelude::*;

use crate::adapter::{Adapters, CamAdapter};
use crate::extract::{ExtractOptions, extract_as};
use crate::model::CamProject;

/// A project found, and the adapter that reads it.
#[derive(Debug, Clone)]
pub struct Found {
    /// Canonical path.
    pub path: PathBuf,
    /// The adapter that reads it.
    pub adapter: &'static dyn CamAdapter,
}

/// What discovery looks for. The default finds every project of a CAM system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoverOptions {
    /// Folder and file names to skip: case-insensitive, `*` matches any run
    /// of characters and `?` one character (`*backup*`, `~*`, `OLD`).
    pub exclude: Vec<String>,
    /// How many folder levels below a root are searched (`Some(0)`: only the
    /// root itself); `None` for no limit.
    pub max_depth: Option<usize>,
    /// Find projects that are one file (archives).
    pub archives: bool,
    /// Find projects that are folders.
    pub folders: bool,
    /// Extensions of other files that are a project each: lower case, without
    /// the dot (`nc`, `pdf`).
    pub files: Vec<String>,
}

impl Default for DiscoverOptions {
    fn default() -> Self {
        DiscoverOptions {
            exclude: Vec::new(),
            max_depth: None,
            archives: true,
            folders: true,
            files: Vec::new(),
        }
    }
}

/// Whether `name` matches the wildcard `pattern` (`*`, `?`), ignoring case.
#[must_use]
pub fn wildcard_match(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.trim().to_lowercase().chars().collect();
    let n: Vec<char> = name.to_lowercase().chars().collect();
    // Greedy matching with backtracking to the last `*`: linear in practice.
    let (mut pi, mut ni) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while ni < n.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == n[ni]) {
            pi += 1;
            ni += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some((pi, ni));
            pi += 1;
        } else if let Some((sp, sn)) = star {
            pi = sp + 1;
            ni = sn + 1;
            star = Some((sp, sn + 1));
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|c| *c == '*')
}

/// Compiled exclusion patterns.
struct Exclusions(Vec<String>);

impl Exclusions {
    fn new(patterns: &[String]) -> Self {
        Exclusions(
            patterns
                .iter()
                .map(|p| p.trim().to_string())
                .filter(|p| !p.is_empty())
                .collect(),
        )
    }

    fn matches(&self, name: &str) -> bool {
        self.0.iter().any(|p| wildcard_match(p, name))
    }
}

/// Whether a project at `path` lies in (or is) a folder or file that
/// `exclude` skips. For previews: discovery itself never enters such folders.
#[must_use]
pub fn is_excluded(path: &str, exclude: &[String]) -> bool {
    let exclusions = Exclusions::new(exclude);
    !exclusions.0.is_empty()
        && path
            .split(['/', '\\'])
            .filter(|s| !s.is_empty())
            .skip(1) // the drive
            .any(|segment| exclusions.matches(segment))
}

/// Find every project `adapters` read under `roots`.
///
/// Those are project files at any depth and project folders (whose insides
/// are not searched further). Directory levels are read in parallel, which pays off on network shares.
/// Every project is found once, in a stable order.
pub fn discover<P: AsRef<Path>>(
    adapters: Adapters,
    roots: &[P],
    options: &DiscoverOptions,
) -> Vec<Found> {
    let search = Search {
        adapters,
        options,
        exclusions: Exclusions::new(&options.exclude),
    };
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for root in roots {
        let root = root.as_ref();
        let found = if root.is_dir() {
            search.walk(root, 0)
        } else {
            root.file_name()
                .and_then(|name| search.of_file(&name.to_string_lossy()))
                .map(|adapter| Found {
                    path: root.to_path_buf(),
                    adapter,
                })
                .into_iter()
                .collect()
        };
        for Found { path, adapter } in found {
            let path = dunce::canonicalize(&path).unwrap_or(path);
            if seen.insert(path.clone()) {
                out.push(Found { path, adapter });
            }
        }
    }
    out
}

/// One discovery run.
struct Search<'a> {
    adapters: Adapters,
    options: &'a DiscoverOptions,
    exclusions: Exclusions,
}

impl Search<'_> {
    /// The adapter of a file named `name`, if such files are looked for.
    fn of_file(&self, name: &str) -> Option<&'static dyn CamAdapter> {
        if let Some(adapter) = self.adapters.of_file(name) {
            return self.options.archives.then_some(adapter);
        }
        let name = name.to_lowercase();
        self.options
            .files
            .iter()
            .any(|e| {
                name.strip_suffix(e.as_str())
                    .is_some_and(|n| n.len() > 1 && n.ends_with('.'))
            })
            .then(|| self.adapters.of_any_file())
            .flatten()
    }

    fn walk(&self, dir: &Path, depth: usize) -> Vec<Found> {
        let Ok(read_dir) = fs::read_dir(dir) else {
            tracing::debug!(
                name: "folder.unreadable",
                { folder.path = %dir.display() },
                "folder could not be listed"
            );
            return Vec::new();
        };
        let mut names = Vec::new();
        let mut subdirs = Vec::new();
        let mut found = Vec::new();
        for entry in read_dir.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let name = entry.file_name().to_string_lossy().into_owned();
            if kind.is_dir() {
                if !self.exclusions.matches(&name) {
                    subdirs.push(entry.path());
                }
            } else if kind.is_file() {
                if let Some(adapter) = self.of_file(&name)
                    && !self.exclusions.matches(&name)
                {
                    found.push(Found {
                        path: entry.path(),
                        adapter,
                    });
                }
                names.push(name.to_ascii_lowercase());
            }
        }
        found.sort_by(|a, b| a.path.cmp(&b.path));
        if let Some(adapter) = self.adapters.of_dir(&names) {
            // Other files in a project are part of it.
            found.retain(|f| !f.adapter.takes_any_file());
            if self.options.folders {
                found.push(Found {
                    path: dir.to_path_buf(),
                    adapter,
                });
            }
            return found;
        }
        if self.options.max_depth.is_some_and(|max| depth >= max) {
            return found;
        }
        subdirs.sort();
        let nested: Vec<Vec<Found>> = subdirs
            .par_iter()
            .map(|d| self.walk(d, depth + 1))
            .collect();
        found.extend(nested.into_iter().flatten());
        found
    }
}

/// Extract many projects in parallel (rayon's global pool); output order
/// matches `found`.
#[must_use]
pub fn extract_all(found: &[Found], options: &ExtractOptions) -> Vec<CamProject> {
    found
        .par_iter()
        .map(|f| extract_as(f.adapter, &f.path, options))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::testing::{ADAPTERS, WITH_FILES};

    #[test]
    fn wildcards() {
        assert!(wildcard_match("*backup*", "Old BACKUP 2023"));
        assert!(wildcard_match("~*", "~$part.prz"));
        assert!(wildcard_match("old", "OLD"));
        assert!(wildcard_match("p?rt*.prz", "part-1.PRZ"));
        assert!(wildcard_match("*", ""));
        assert!(!wildcard_match("old", "older"));
        assert!(!wildcard_match("*backup", "backup copy"));
        assert!(wildcard_match("a*b*c", "a__b__b__c"));
        assert!(!wildcard_match("a*b*c", "a__b__b__"));
    }

    #[test]
    fn exclusion_preview() {
        let exclude = vec!["*backup*".to_string(), " ".to_string()];
        assert!(is_excluded(r"D:\jobs\Backup 2023\x.prz", &exclude));
        assert!(!is_excluded(r"D:\jobs\acme\x.prz", &exclude));
        assert!(!is_excluded(r"D:\jobs\acme\x.prz", &[]));
    }

    /// A tree with archives and project folders at several depths.
    fn tree() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let file = |rel: &str| {
            let path = root.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, b"x").unwrap();
        };
        file("acme/a.zipcam");
        file("acme/folder/job.zipcam.txt");
        file("acme/folder/inside.zipcam");
        file("acme/deep/deeper/b.onecam");
        file("Backup 2023/c.zipcam");
        file("~$lock.zipcam");
        dir
    }

    fn names(found: &[Found], root: &Path) -> Vec<String> {
        let root = dunce::canonicalize(root).unwrap();
        let mut names: Vec<String> = found
            .iter()
            .map(|p| {
                p.path
                    .strip_prefix(&root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect();
        names.sort();
        names
    }

    #[test]
    fn discovery_options() {
        let dir = tree();
        let root = dir.path();
        let all = names(
            &discover(ADAPTERS, &[root], &DiscoverOptions::default()),
            root,
        );
        assert_eq!(
            all,
            [
                "Backup 2023/c.zipcam",
                "acme/a.zipcam",
                "acme/deep/deeper/b.onecam",
                "acme/folder",
                "acme/folder/inside.zipcam",
                "~$lock.zipcam"
            ]
        );
        let with = |options: DiscoverOptions| names(&discover(ADAPTERS, &[root], &options), root);
        assert_eq!(
            with(DiscoverOptions {
                exclude: vec!["*backup*".into(), "~*".into(), "deep".into()],
                ..DiscoverOptions::default()
            }),
            ["acme/a.zipcam", "acme/folder", "acme/folder/inside.zipcam"]
        );
        assert_eq!(
            with(DiscoverOptions {
                max_depth: Some(2),
                ..DiscoverOptions::default()
            }),
            [
                "Backup 2023/c.zipcam",
                "acme/a.zipcam",
                "acme/folder",
                "acme/folder/inside.zipcam",
                "~$lock.zipcam"
            ],
            "acme/deep/deeper is three levels below the root"
        );
        assert_eq!(
            with(DiscoverOptions {
                max_depth: Some(1),
                ..DiscoverOptions::default()
            }),
            ["Backup 2023/c.zipcam", "acme/a.zipcam", "~$lock.zipcam"],
            "only the root and the folders right below it"
        );
        assert_eq!(
            with(DiscoverOptions {
                archives: false,
                ..DiscoverOptions::default()
            }),
            ["acme/folder"]
        );
        let folders_off = with(DiscoverOptions {
            folders: false,
            ..DiscoverOptions::default()
        });
        assert!(!folders_off.contains(&"acme/folder".to_string()));
        assert!(
            folders_off.contains(&"acme/folder/inside.zipcam".to_string()),
            "archives inside a project folder are still found"
        );
    }

    #[test]
    fn other_files() {
        let dir = tree();
        let root = dir.path();
        for name in [
            "acme/a.nc",
            "acme/B.NC",
            "acme/a.pdf",
            "acme/.nc",
            "acme/xnc",
            "acme/folder/inside.nc",
            "acme/folder/ja1/deeper.nc",
            "Backup 2023/old.nc",
        ] {
            let path = root.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, b"x").unwrap();
        }
        let options = |files: &[&str]| DiscoverOptions {
            exclude: vec!["*backup*".into()],
            archives: false,
            folders: false,
            files: files.iter().map(std::string::ToString::to_string).collect(),
            ..DiscoverOptions::default()
        };
        let find =
            |adapters, files: &[&str]| names(&discover(adapters, &[root], &options(files)), root);
        assert_eq!(find(WITH_FILES, &["nc"]), ["acme/B.NC", "acme/a.nc"]);
        assert_eq!(find(WITH_FILES, &["pdf"]), ["acme/a.pdf"]);
        assert_eq!(find(WITH_FILES, &[]), [] as [std::string::String; 0]);
        assert_eq!(find(ADAPTERS, &["nc"]), [] as [std::string::String; 0]);
        assert!(
            find(WITH_FILES, &["zipcam"]).is_empty(),
            "a CAM system's file is no other file"
        );
        assert_eq!(
            discover(WITH_FILES, &[root.join("acme/a.nc")], &options(&["nc"])).len(),
            1
        );
    }
}
