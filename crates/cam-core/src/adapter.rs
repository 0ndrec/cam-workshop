//! Ports for CAM systems, which adapters implement.
//!
//! An adapter is everything the workshop knows about one CAM system:
//!
//! - [`CamAdapter`]: its projects on disk. Which files and folders they are,
//!   and how one is read into the common [`CamProject`].
//! - [`LiveCam`]: the system running on this computer, for adapters that can
//!   talk to it. Opening a project in it, and what it has open.
//!
//! Discovery, the index, the command line and the application work with the
//! [`Adapters`] they are given and know no system by name. Each adapter is a
//! crate (`cam-solidcam`); `cam-adapters` lists them. How to write one:
//! `docs/adapters.md`.

use std::error::Error;
use std::fmt;
use std::path::Path;

use crate::extract::{ExtractError, ExtractOptions, extract_as, extract_unknown};
use crate::model::CamProject;
use crate::source;

/// A CAM system's projects on disk. A project is one file (an archive or a
/// document) or a folder.
pub trait CamAdapter: Send + Sync {
    /// Short name stored with every indexed project (`solidcam`): lower-case
    /// letters and digits. Never change it: the index finds a project's
    /// adapter by it.
    fn id(&self) -> &'static str;

    /// Name of the system to show (`SolidCAM`).
    fn name(&self) -> &'static str;

    /// Extensions of the files that are a project each: lower case, without
    /// the dot (`prz`).
    fn file_extensions(&self) -> &'static [&'static str];

    /// Whether a folder holding files of these names (lower case) is a
    /// project. Folders below a project are not searched.
    fn is_project_dir(&self, names: &[String]) -> bool;

    /// Whether any file can be a project of it. Which files are, the user
    /// chooses by extension ([`DiscoverOptions::files`]); one that belongs to
    /// a project of another adapter never is.
    ///
    /// [`DiscoverOptions::files`]: crate::scan::DiscoverOptions::files
    fn takes_any_file(&self) -> bool {
        false
    }

    /// Version of the reading rules, from 1. Raise it whenever a change
    /// alters what [`read`](Self::read) finds, so that indexes read this
    /// system's projects again (and only those).
    fn extractor_version(&self) -> u32;

    /// Read the project at `path` into `project`.
    ///
    /// The path, name and customer are filled in already, for a file its size
    /// and date too; `read` adds the rest, for a folder including its size and
    /// date.
    ///
    /// # Errors
    ///
    /// If the project cannot be read; what was read before that is kept in
    /// `project`.
    fn read(
        &self,
        path: &Path,
        project: &mut CamProject,
        options: &ExtractOptions,
    ) -> Result<(), ExtractError>;

    /// Read one file of a project; `rel` is its path inside the project as
    /// [`read`](Self::read) stored it (such as [`CamProject::target_stl`]).
    /// By default a project is a folder or a ZIP archive.
    ///
    /// # Errors
    ///
    /// If the project cannot be read or has no file `rel`.
    fn read_file(&self, project: &Path, rel: &str) -> Result<Vec<u8>, ExtractError> {
        source::read_file(project, rel)
    }

    /// The running system, if this adapter can talk to it on this computer's
    /// operating system.
    fn live(&self) -> Option<&dyn LiveCam> {
        None
    }
}

/// Why a running system did not do what was asked.
pub type LiveError = Box<dyn Error + Send + Sync>;

/// A CAM system running on this computer.
///
/// `connection` is what the adapter needs to reach it, from the settings
/// (for SolidCAM the `ProgID` of its automation). Calls block until the system
/// answers: make them off the UI thread.
pub trait LiveCam: Send + Sync {
    /// The connection of an ordinary installation.
    fn default_connection(&self) -> &'static str;

    /// What the connection is, for the settings (`Automation ProgID`).
    fn connection_label(&self) -> &'static str;

    /// Whether the system is running; an error when it cannot be reached.
    ///
    /// # Errors
    ///
    /// If the CAM system cannot be asked, such as when it is not installed.
    fn is_running(&self, connection: &str) -> Result<bool, LiveError>;

    /// Open the project at `path` in it.
    ///
    /// # Errors
    ///
    /// If the CAM system cannot be reached or does not open the project.
    fn open(&self, connection: &str, path: &Path) -> Result<(), LiveError>;

    /// What it has open.
    fn seen_open(&self, connection: &str) -> SeenOpen;

    /// Whether the project at `path` is the copy open as the document `name`
    /// ([`SeenOpen::Documents`]); tells copies of one name apart.
    fn is_open_copy(&self, path: &Path, name: &str) -> bool {
        let _ = (path, name);
        false
    }
}

/// What a running system has open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SeenOpen {
    /// The system told which project it is, if any.
    Project(Option<OpenProject>),
    /// Only the names of its open documents are known (without extension, the
    /// active one first); some may be projects.
    Documents(Vec<String>),
}

/// The project a system has open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenProject {
    /// Path of its file, as the system tells it.
    pub path: String,
    /// Its machine; empty when not told.
    pub machine: String,
}

impl fmt::Debug for dyn CamAdapter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

/// The adapters in use. Where two claim the same file or folder, the first
/// one gets it.
#[derive(Debug, Clone, Copy)]
pub struct Adapters(pub &'static [&'static dyn CamAdapter]);

impl Adapters {
    /// Every adapter, in order.
    pub fn iter(self) -> impl Iterator<Item = &'static dyn CamAdapter> {
        self.0.iter().copied()
    }

    /// The adapter of a project indexed with this [`CamProject::system`].
    #[must_use]
    pub fn by_id(self, id: &str) -> Option<&'static dyn CamAdapter> {
        self.iter().find(|a| a.id() == id)
    }

    /// The adapter whose projects are files named like `name`.
    #[must_use]
    pub fn of_file(self, name: &str) -> Option<&'static dyn CamAdapter> {
        let (_, extension) = name.rsplit_once('.')?;
        self.iter().find(|a| {
            a.file_extensions()
                .iter()
                .any(|e| e.eq_ignore_ascii_case(extension))
        })
    }

    /// The adapter a folder holding files of these names (lower case) is a
    /// project of.
    #[must_use]
    pub fn of_dir(self, names: &[String]) -> Option<&'static dyn CamAdapter> {
        self.iter().find(|a| a.is_project_dir(names))
    }

    /// The adapter for the files that are no CAM system's projects.
    #[must_use]
    pub fn of_any_file(self) -> Option<&'static dyn CamAdapter> {
        self.iter().find(|a| a.takes_any_file())
    }

    /// The adapter the file or folder at `path` is a project of.
    #[must_use]
    pub fn of_path(self, path: impl AsRef<Path>) -> Option<&'static dyn CamAdapter> {
        let path = path.as_ref();
        if !path.is_dir() {
            return self
                .of_file(&path.file_name()?.to_string_lossy())
                .or_else(|| self.of_any_file());
        }
        let names: Vec<String> = std::fs::read_dir(path)
            .ok()?
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .map(|e| e.file_name().to_string_lossy().to_ascii_lowercase())
            .collect();
        self.of_dir(&names)
    }

    /// Extract the project at `path`. Never fails: a project that cannot be
    /// read is returned with [`CamProject::error`] set and whatever was read
    /// before the failure.
    #[must_use]
    pub fn extract(self, path: impl AsRef<Path>, options: &ExtractOptions) -> CamProject {
        let path = path.as_ref();
        match self.of_path(path) {
            Some(adapter) => extract_as(adapter, path, options),
            None => extract_unknown(path, options),
        }
    }

    /// Read one file of the project at `project`
    /// ([`CamAdapter::read_file`]).
    ///
    /// # Errors
    ///
    /// If no adapter reads the project, it cannot be read, or it has no file
    /// `rel`.
    pub fn read_file(self, project: impl AsRef<Path>, rel: &str) -> Result<Vec<u8>, ExtractError> {
        let project = project.as_ref();
        self.of_path(project)
            .ok_or_else(ExtractError::unsupported)?
            .read_file(project, rel)
    }

    /// Every extension of a project file, with its dot (`.prz`).
    #[must_use]
    pub fn file_extensions(self) -> Vec<String> {
        self.iter()
            .flat_map(CamAdapter::file_extensions)
            .map(|e| format!(".{e}"))
            .collect()
    }

    /// The names of the CAM systems (`SolidCAM`).
    #[must_use]
    pub fn names(self) -> Vec<&'static str> {
        self.iter()
            .filter(|a| !a.takes_any_file())
            .map(CamAdapter::name)
            .collect()
    }
}

/// Two made-up systems for the tests of this crate, and any other files.
#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    /// Projects are `.zipcam` files and folders with a `job.zipcam.txt`.
    pub struct ZipCam;
    /// Projects are `.onecam` files only, a machine name each.
    pub struct OneCam;

    /// Any other file is a project, with nothing read from it.
    pub struct Other;

    pub const ADAPTERS: Adapters = Adapters(&[&ZipCam, &OneCam]);
    pub const WITH_FILES: Adapters = Adapters(&[&ZipCam, &OneCam, &Other]);

    impl CamAdapter for Other {
        fn id(&self) -> &'static str {
            "other"
        }
        fn name(&self) -> &'static str {
            "Other"
        }
        fn file_extensions(&self) -> &'static [&'static str] {
            &[]
        }
        fn is_project_dir(&self, _: &[String]) -> bool {
            false
        }
        fn takes_any_file(&self) -> bool {
            true
        }
        fn extractor_version(&self) -> u32 {
            1
        }
        fn read(
            &self,
            _: &Path,
            _: &mut CamProject,
            _: &ExtractOptions,
        ) -> Result<(), ExtractError> {
            Ok(())
        }
    }

    impl CamAdapter for ZipCam {
        fn id(&self) -> &'static str {
            "zipcam"
        }
        fn name(&self) -> &'static str {
            "ZipCAM"
        }
        fn file_extensions(&self) -> &'static [&'static str] {
            &["zipcam"]
        }
        fn is_project_dir(&self, names: &[String]) -> bool {
            names.iter().any(|n| n == "job.zipcam.txt")
        }
        fn extractor_version(&self) -> u32 {
            3
        }
        fn read(
            &self,
            _: &Path,
            project: &mut CamProject,
            _: &ExtractOptions,
        ) -> Result<(), ExtractError> {
            project.machine = "ZIP MILL".into();
            Ok(())
        }
    }

    impl CamAdapter for OneCam {
        fn id(&self) -> &'static str {
            "onecam"
        }
        fn name(&self) -> &'static str {
            "OneCAM"
        }
        fn file_extensions(&self) -> &'static [&'static str] {
            &["onecam"]
        }
        fn is_project_dir(&self, _: &[String]) -> bool {
            false
        }
        fn extractor_version(&self) -> u32 {
            1
        }
        fn read(
            &self,
            path: &Path,
            project: &mut CamProject,
            _: &ExtractOptions,
        ) -> Result<(), ExtractError> {
            project.machine = std::fs::read_to_string(path)?;
            Ok(())
        }
        fn read_file(&self, _: &Path, rel: &str) -> Result<Vec<u8>, ExtractError> {
            Ok(rel.as_bytes().to_vec())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{ADAPTERS, WITH_FILES};
    use super::*;

    #[test]
    fn finding_the_adapter() {
        let id = |a: Option<&'static dyn CamAdapter>| a.map(super::CamAdapter::id);
        assert_eq!(id(ADAPTERS.of_file("Part.ZIPCAM")), Some("zipcam"));
        assert_eq!(id(ADAPTERS.of_file("part.onecam")), Some("onecam"));
        assert_eq!(id(ADAPTERS.of_file("part.onecam.bak")), None);
        assert_eq!(id(ADAPTERS.of_file("onecam")), None);
        assert_eq!(id(ADAPTERS.by_id("onecam")), Some("onecam"));
        assert_eq!(id(ADAPTERS.by_id("")), None);
        assert_eq!(ADAPTERS.file_extensions(), [".zipcam", ".onecam"]);
        assert_eq!(ADAPTERS.names(), ["ZipCAM", "OneCAM"]);

        let dir = tempfile::tempdir().unwrap();
        assert_eq!(id(ADAPTERS.of_path(dir.path())), None);
        std::fs::write(dir.path().join("Job.zipcam.txt"), "").unwrap();
        assert_eq!(id(ADAPTERS.of_path(dir.path())), Some("zipcam"));
    }

    /// A file of no system is one of any files; a folder is not.
    #[test]
    fn files_of_no_system() {
        let id = |a: Option<&'static dyn CamAdapter>| a.map(super::CamAdapter::id);
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str| dir.path().join(name);
        assert_eq!(id(ADAPTERS.of_path(file("a.pdf"))), None);
        assert_eq!(id(WITH_FILES.of_path(file("a.pdf"))), Some("other"));
        assert_eq!(id(WITH_FILES.of_path(file("a.onecam"))), Some("onecam"));
        assert_eq!(id(WITH_FILES.of_path(dir.path())), None);
        assert_eq!(id(WITH_FILES.of_file("a.pdf")), None);
        assert_eq!(WITH_FILES.names(), ADAPTERS.names());
    }

    /// Each project is read by its own adapter, files of a project too.
    #[test]
    fn reading_by_adapter() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("p.onecam");
        std::fs::write(&file, "ONE LATHE").unwrap();
        let p = ADAPTERS.extract(&file, &ExtractOptions::default());
        assert_eq!(
            (p.system.as_str(), p.extractor_version, p.machine.as_str()),
            ("onecam", 1, "ONE LATHE")
        );
        assert_eq!((p.project_name.as_str(), p.file_size), ("p", 9));
        assert_eq!(ADAPTERS.read_file(&file, "inner").unwrap(), b"inner");

        let folder = dir.path().join("job");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("job.zipcam.txt"), "text").unwrap();
        let p = ADAPTERS.extract(&folder, &ExtractOptions::default());
        assert_eq!((p.system.as_str(), p.extractor_version), ("zipcam", 3));
        assert_eq!(
            ADAPTERS.read_file(&folder, "job.zipcam.txt").unwrap(),
            b"text"
        );
        let unknown = ADAPTERS.read_file(dir.path(), "x").unwrap_err();
        assert!(unknown.is_unsupported(), "{unknown}");
    }
}
