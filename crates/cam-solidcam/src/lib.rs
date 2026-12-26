//! The SolidCAM adapter.
//!
//! - [`project`] reads its projects: `.prz` archives and project folders.
//! - [`automation`] talks to the running SolidCAM through its automation
//!   server, `scautom.dll`; [`documents`] is the fallback where that is not
//!   installed, the documents SolidWorks' windows name.
//!
//! [`SolidCam`] offers both through the ports of [`cam_core::adapter`].

use std::path::Path;

use cam_core::adapter::{CamAdapter, LiveCam, LiveError, OpenProject, SeenOpen};
use cam_core::extract::{ExtractError, ExtractOptions};
use cam_core::model::CamProject;

pub mod automation;
#[cfg(windows)]
pub mod dispatch;
pub mod documents;
pub mod project;

/// The SolidCAM adapter.
#[derive(Debug, Clone, Copy)]
pub struct SolidCam;

impl CamAdapter for SolidCam {
    fn id(&self) -> &'static str {
        "solidcam"
    }

    fn name(&self) -> &'static str {
        "SolidCAM"
    }

    fn file_extensions(&self) -> &'static [&'static str] {
        &["prz"]
    }

    fn is_project_dir(&self, names: &[String]) -> bool {
        project::is_project_dir(names)
    }

    fn extractor_version(&self) -> u32 {
        project::EXTRACTOR_VERSION
    }

    fn read(
        &self,
        path: &Path,
        project: &mut CamProject,
        options: &ExtractOptions,
    ) -> Result<(), ExtractError> {
        project::read_project(path, project, options)
    }

    /// SolidCAM runs on Windows only.
    fn live(&self) -> Option<&dyn LiveCam> {
        cfg!(windows).then_some(self)
    }
}

/// The connection is the `ProgID` of the automation server.
impl LiveCam for SolidCam {
    fn default_connection(&self) -> &'static str {
        automation::DEFAULT_PROG_ID
    }

    fn connection_label(&self) -> &'static str {
        "Automation ProgID"
    }

    fn is_running(&self, connection: &str) -> Result<bool, LiveError> {
        Ok(automation::status(connection)? == automation::Status::Running)
    }

    fn open(&self, connection: &str, path: &Path) -> Result<(), LiveError> {
        Ok(automation::open(connection, path)?)
    }

    fn seen_open(&self, connection: &str) -> SeenOpen {
        match automation::open_part(connection) {
            Ok(part) => SeenOpen::Project(part.map(|part| OpenProject {
                path: part.path,
                machine: part.machine,
            })),
            Err(e) => {
                tracing::trace!(
                    name: "automation.unavailable",
                    { error = %e },
                    "open project is taken from the windows of SolidWorks"
                );
                SeenOpen::Documents(documents::open_documents())
            }
        }
    }

    fn is_open_copy(&self, path: &Path, name: &str) -> bool {
        documents::is_locked(path, name)
    }
}
