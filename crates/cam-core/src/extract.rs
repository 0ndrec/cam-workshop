//! Reading one project, whichever CAM system it is of.
//!
//! What is common to all systems is done here: the project's name and path,
//! its customer, the renames of the settings, and errors. The files are read
//! by the adapter of the project's CAM system ([`CamAdapter`]).

use std::backtrace::Backtrace;
use std::collections::BTreeMap;
use std::error::Error;
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::adapter::CamAdapter;
use crate::model::CamProject;
use crate::patterns::PatternSet;

/// User-configured patterns for metadata fields (Settings › Project details).
/// Tried before the built-in heuristics.
#[derive(Debug, Clone, Default)]
pub struct FieldPatterns {
    /// Rules for the machine.
    pub machine: PatternSet,
    /// Rules for the post-processor.
    pub post_processor: PatternSet,
    /// Rules for the material.
    pub material: PatternSet,
    /// Rules for the type of the stock.
    pub raw_stock_type: PatternSet,
}

/// Renames of extracted values, such as a shop's own names for its machines
/// or one spelling for a customer. Names match ignoring case and surrounding
/// spaces.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Aliases(BTreeMap<String, String>);

impl Aliases {
    /// Pairs of (name as extracted, name to show); pairs with an empty side
    /// are ignored.
    pub fn new<I, A, B>(pairs: I) -> Self
    where
        I: IntoIterator<Item = (A, B)>,
        A: AsRef<str>,
        B: AsRef<str>,
    {
        Aliases(
            pairs
                .into_iter()
                .filter_map(|(from, to)| {
                    let (from, to) = (from.as_ref().trim(), to.as_ref().trim());
                    (!from.is_empty() && !to.is_empty())
                        .then(|| (from.to_lowercase(), to.to_string()))
                })
                .collect(),
        )
    }

    /// Whether nothing is renamed.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// How many names are renamed.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// The new name for `value`, if it has one.
    pub fn get(&self, value: &str) -> Option<&str> {
        if self.0.is_empty() {
            return None;
        }
        self.0.get(&value.trim().to_lowercase()).map(String::as_str)
    }

    /// `value` renamed, or unchanged.
    #[must_use]
    pub fn apply<'a>(&'a self, value: &'a str) -> &'a str {
        self.get(value).unwrap_or(value)
    }
}

/// How the files of a project are read, where that depends on the shop: on its
/// post-processors, its tool names and its language.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReadOptions {
    /// Extensions of posted programs: lower case, without the dot.
    pub programs: Vec<String>,
    /// Words that come with a number in the tool names of programs and are no
    /// part of the name (`KEGEL` in `DRILL 6 KEGEL 90`).
    pub tool_words: Vec<String>,
    /// Code page of text that is not Unicode ([`Letters`](crate::text::Letters)).
    pub code_page: Option<u16>,
}

impl ReadOptions {
    /// The programs of most posts.
    pub fn usual_programs() -> Vec<String> {
        ["tap", "nc"].map(String::from).to_vec()
    }

    /// Whether files with this `extension` are NC programs.
    #[must_use]
    pub fn is_program(&self, extension: &str) -> bool {
        self.programs
            .iter()
            .any(|p| p.eq_ignore_ascii_case(extension))
    }
}

impl Default for ReadOptions {
    fn default() -> Self {
        ReadOptions {
            programs: Self::usual_programs(),
            tool_words: Vec::new(),
            code_page: None,
        }
    }
}

/// How projects are read, and what is made of what they say.
#[derive(Debug, Clone, Default)]
pub struct ExtractOptions {
    /// How their files are read.
    pub read: ReadOptions,
    /// Patterns that derive the customer name from the project path.
    pub customer: PatternSet,
    /// Rules for the other details.
    pub fields: FieldPatterns,
    /// Applied to the machine name after extraction.
    pub machine_aliases: Aliases,
    /// Applied to the customer name after the customer patterns.
    pub customer_aliases: Aliases,
}

/// Why a project could not be read.
#[derive(Debug)]
pub struct ExtractError {
    reason: Reason,
    backtrace: Backtrace,
}

#[derive(Debug, thiserror::Error)]
enum Reason {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("corrupted archive: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("not a project of a supported CAM system")]
    Unsupported,
}

impl ExtractError {
    fn new(reason: Reason) -> Self {
        Self {
            reason,
            backtrace: Backtrace::capture(),
        }
    }

    /// The error of a path that is no project of any supported system.
    #[must_use]
    pub fn unsupported() -> Self {
        Self::new(Reason::Unsupported)
    }

    /// The file or folder could not be read.
    #[must_use]
    pub fn is_io(&self) -> bool {
        matches!(self.reason, Reason::Io(_))
    }

    /// The archive is damaged.
    #[must_use]
    pub fn is_corrupted(&self) -> bool {
        matches!(self.reason, Reason::Zip(_))
    }

    /// No supported system has such projects.
    #[must_use]
    pub fn is_unsupported(&self) -> bool {
        matches!(self.reason, Reason::Unsupported)
    }

    /// Where it happened, with `RUST_BACKTRACE` set. The message leaves it
    /// out, as it is shown to people.
    #[must_use]
    pub fn backtrace(&self) -> &Backtrace {
        &self.backtrace
    }
}

impl fmt::Display for ExtractError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.reason.fmt(f)
    }
}

impl Error for ExtractError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.reason.source()
    }
}

impl From<std::io::Error> for ExtractError {
    fn from(e: std::io::Error) -> Self {
        Self::new(e.into())
    }
}

impl From<zip::result::ZipError> for ExtractError {
    fn from(e: zip::result::ZipError) -> Self {
        Self::new(e.into())
    }
}

/// Size and modification date of a project file, as projects store them.
///
/// Lets an index skip files that have not changed. `None` for folders (their
/// stamp depends on their contents) and unreadable paths.
#[must_use]
pub fn file_stamp(path: impl AsRef<Path>) -> Option<(u64, String)> {
    let path = path.as_ref();
    let meta = std::fs::metadata(path).ok()?;
    meta.is_file()
        .then(|| (meta.len(), iso_local(meta.modified().ok())))
}

/// Extract a project of `adapter`'s system
/// ([`Adapters::extract`](crate::adapter::Adapters::extract) finds the
/// adapter). Never fails: see there.
pub fn extract_as(
    adapter: &dyn CamAdapter,
    path: impl AsRef<Path>,
    options: &ExtractOptions,
) -> CamProject {
    let path = path.as_ref();
    let mut project = describe(path, options);
    project.system = adapter.id().to_string();
    project.extractor_version = adapter.extractor_version();
    let path = PathBuf::from(&project.source_path);
    let read = adapter.read(&path, &mut project, options);
    finish(project, read, options)
}

/// What is known of a path no adapter reads, with the reason as the error.
pub(crate) fn extract_unknown(path: &Path, options: &ExtractOptions) -> CamProject {
    let error = match std::fs::metadata(path) {
        Ok(_) => ExtractError::unsupported(),
        Err(e) => e.into(),
    };
    finish(describe(path, options), Err(error), options)
}

/// What the path alone tells: the name, the customer, a file's size and date.
fn describe(path: &Path, options: &ExtractOptions) -> CamProject {
    let path = dunce::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let is_compressed = !path.is_dir();
    let name = if is_compressed {
        path.file_stem()
    } else {
        path.file_name()
    };
    let source_path = path.display().to_string();
    let (file_size, modified_date) = file_stamp(&path).unwrap_or_default();
    CamProject {
        customer: options
            .customer
            .customer_name(&source_path)
            .map_or_default(|name| options.customer_aliases.apply(&name).to_string()),
        source_path,
        project_name: name.map_or_default(|n| n.to_string_lossy().into_owned()),
        is_compressed,
        file_size,
        modified_date,
        ..CamProject::default()
    }
}

/// Apply the renames, and record why reading failed.
fn finish(
    mut project: CamProject,
    read: Result<(), ExtractError>,
    options: &ExtractOptions,
) -> CamProject {
    if let Some(alias) = options.machine_aliases.get(&project.machine) {
        project.machine = alias.to_string();
    }
    if let Err(e) = read {
        tracing::warn!(
            name: "project.read.failed",
            { project.path = %project.source_path, error = %e },
            "project could not be read"
        );
        project.error = Some(e.to_string());
        if project.modified_date.is_empty()
            && let Ok(meta) = std::fs::metadata(&project.source_path)
        {
            project.modified_date = iso_local(meta.modified().ok());
        }
    }
    project
}

/// Local time as ISO 8601 without zone; microseconds only when non-zero.
#[must_use]
pub fn iso_local(time: Option<SystemTime>) -> String {
    let Some(time) = time else {
        return String::new();
    };
    let local: chrono::DateTime<chrono::Local> = time.into();
    let micros = local.timestamp_subsec_micros();
    let base = local.format("%Y-%m-%dT%H:%M:%S").to_string();
    if micros == 0 {
        base
    } else {
        format!("{base}.{micros:06}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::testing::{ADAPTERS, ZipCam};

    #[test]
    fn aliases_rename_extracted_names() {
        let aliases = Aliases::new([("HAAS 5X AB 1", "Haas UMC #2"), ("", "ignored"), ("x", " ")]);
        assert_eq!(aliases.len(), 1);
        assert_eq!(aliases.apply(" haas 5x ab 1 "), "Haas UMC #2");
        assert_eq!(aliases.apply("DOOSAN"), "DOOSAN");
        assert_eq!(Aliases::default().get("x"), None);

        // Applied to every project, also to customers named by the path patterns.
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("acme corp").join("part");
        std::fs::create_dir_all(&project).unwrap();
        let options = ExtractOptions {
            customer: PatternSet::parse(&["seg:-2"]).0,
            customer_aliases: Aliases::new([("Acme Corp", "ACME")]),
            machine_aliases: Aliases::new([("zip mill", "Mill 1")]),
            ..ExtractOptions::default()
        };
        let p = extract_as(&ZipCam, &project, &options);
        assert_eq!(
            (p.customer.as_str(), p.machine.as_str()),
            ("ACME", "Mill 1")
        );
    }

    #[test]
    fn projects_of_no_system() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("notes");
        std::fs::create_dir(&project).unwrap();
        std::fs::write(project.join("readme.txt"), "x").unwrap();
        let p = ADAPTERS.extract(&project, &ExtractOptions::default());
        assert_eq!((p.project_name.as_str(), p.system.as_str()), ("notes", ""));
        assert_eq!(p.error, Some(ExtractError::unsupported().to_string()));
        assert_ne!(p.modified_date, "");

        let gone = ADAPTERS.extract(dir.path().join("gone"), &ExtractOptions::default());
        assert!(gone.error.unwrap().starts_with("I/O error"));
        let gone = ADAPTERS.extract(dir.path().join("gone.onecam"), &ExtractOptions::default());
        assert_eq!(gone.system, "onecam");
        assert!(gone.error.unwrap().starts_with("I/O error"));
    }
}
