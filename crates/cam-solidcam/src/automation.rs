//! SolidCAM automation over COM.
//!
//! SolidCAM registers an automation server, `scautom.dll` (`ProgID`
//! `SolidCAM.Automation` by default; reference:
//! <https://solidcam.com/wp-content/uploads/2025/07/reference.pdf>). It is
//! used late-bound through `IDispatch`, like the former Python version did
//! with `win32com`. The application calls `IsSolidCamRunning()`,
//! `Open(part_path, model_path)`, and reads the open part's `Type`, `Path`
//! and `CurrentMachineName`.
//!
//! Every public function runs on its own short-lived single-threaded
//! apartment, so callers need no COM setup and may call from any thread
//! (they block until SolidCAM answers, so call them off the UI thread).

use std::backtrace::Backtrace;
use std::fmt;
use std::path::Path;

/// The server an ordinary installation registers.
pub const DEFAULT_PROG_ID: &str = "SolidCAM.Automation";

/// Why SolidCAM did not do what was asked.
#[derive(Debug)]
pub struct Error {
    reason: Reason,
    backtrace: Backtrace,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum Reason {
    #[error("{0} is not registered (SolidCAM automation is not installed)")]
    NotRegistered(String),
    #[error("{name}: {message}")]
    Call { name: String, message: String },
    #[error("COM error: {0}")]
    Com(String),
    #[error("SolidCAM did not open {0}")]
    Refused(String),
    #[cfg(not(windows))]
    #[error("SolidCAM automation needs Windows")]
    Unsupported,
}

impl Error {
    /// The automation server is not installed on this computer.
    #[must_use]
    pub fn is_not_registered(&self) -> bool {
        matches!(self.reason, Reason::NotRegistered(_))
    }

    /// The server answered a call with an error, or knows no such call.
    #[must_use]
    pub fn is_failed_call(&self) -> bool {
        matches!(self.reason, Reason::Call { .. })
    }

    /// SolidCAM said that it did not open the part.
    #[must_use]
    pub fn is_refused(&self) -> bool {
        matches!(self.reason, Reason::Refused(_))
    }

    /// Where it happened, with `RUST_BACKTRACE` set. The message leaves it
    /// out, as it is shown to people.
    #[must_use]
    pub fn backtrace(&self) -> &Backtrace {
        &self.backtrace
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.reason.fmt(f)
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.reason.source()
    }
}

impl From<Reason> for Error {
    fn from(reason: Reason) -> Self {
        Self {
            reason,
            backtrace: Backtrace::capture(),
        }
    }
}

/// The result of asking SolidCAM.
pub type Result<T> = std::result::Result<T, Error>;

/// What the automation server reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Connected and SolidCAM is running.
    Running,
    /// The server answered but SolidCAM itself is not running.
    NotRunning,
}

/// Connect to `prog_id` and ask whether SolidCAM is running.
///
/// # Errors
///
/// If the server is not installed or does not answer.
pub fn status(prog_id: &str) -> Result<Status> {
    imp::status(prog_id)
}

/// Open a part (`.prz` archive or project folder) in SolidCAM.
///
/// # Errors
///
/// If the server is not installed or does not answer, or SolidCAM does not open the part.
pub fn open(prog_id: &str, part: impl AsRef<Path>) -> Result<()> {
    let part = part.as_ref();
    imp::open(prog_id, part)
}

/// The CAM-Part SolidCAM has open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenPart {
    /// `Path`: where the part is (`D:\Jobs\10018-X20048A-00.prz`).
    pub path: String,
    /// `CurrentMachineName`: its machine; empty when not told.
    pub machine: String,
}

/// Ask SolidCAM which CAM-Part it has open: `Ok(None)` when SolidCAM is not
/// running or its active document is no CAM-Part (`Type` ≤ 0).
///
/// # Errors
///
/// If the server is not installed or does not answer.
pub fn open_part(prog_id: &str) -> Result<Option<OpenPart>> {
    imp::open_part(prog_id)
}

#[cfg(windows)]
mod imp {
    use std::path::Path;

    use super::{OpenPart, Reason, Result, Status};
    use crate::dispatch::{Dispatch, Variant, with_object};

    pub fn status(prog_id: &str) -> Result<Status> {
        with_object(prog_id, |app: &Dispatch| {
            Ok(if app.call("IsSolidCamRunning", &[])?.to_bool() {
                Status::Running
            } else {
                Status::NotRunning
            })
        })
    }

    pub fn open_part(prog_id: &str) -> Result<Option<OpenPart>> {
        with_object(prog_id, |app: &Dispatch| {
            if !app.call("IsSolidCamRunning", &[])?.to_bool() {
                return Ok(None);
            }
            // -2: SolidCAM not running, -1: no open document, 0: not a CAM
            // part, 1–4: milling, turning, turn-mill, wire cut.
            if app.call("Type", &[])?.to_i32().unwrap_or(0) <= 0 {
                return Ok(None);
            }
            let path = app.call("Path", &[])?.to_text().trim().to_string();
            if path.is_empty() {
                return Ok(None);
            }
            let machine = app
                .call("CurrentMachineName", &[])
                .map_or_default(|v| v.to_text().trim().to_string());
            Ok(Some(OpenPart { path, machine }))
        })
    }

    pub fn open(prog_id: &str, part: &Path) -> Result<()> {
        let path = std::path::absolute(part)
            .map_err(|e| Reason::Com(e.to_string()))?
            .to_string_lossy()
            .into_owned();
        with_object(prog_id, move |app: &Dispatch| {
            let result = app.call("Open", &[Variant::from(path.as_str()), Variant::from("")])?;
            // Older servers return nothing; newer ones return success as a bool.
            if result.is_empty() || result.to_bool() {
                Ok(())
            } else {
                Err(Reason::Refused(path.clone()).into())
            }
        })
    }
}

#[cfg(not(windows))]
mod imp {
    use std::path::Path;

    use super::{OpenPart, Reason, Result, Status};

    pub fn status(_prog_id: &str) -> Result<Status> {
        Err(Reason::Unsupported.into())
    }

    pub fn open_part(_prog_id: &str) -> Result<Option<OpenPart>> {
        Err(Reason::Unsupported.into())
    }

    pub fn open(_prog_id: &str, _part: &Path) -> Result<()> {
        Err(Reason::Unsupported.into())
    }
}
