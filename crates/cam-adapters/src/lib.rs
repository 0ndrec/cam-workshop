//! The adapters of the CAM systems CAM-workshop supports, and of any files.
//!
//! The one place that names them: a new adapter crate is added to
//! [`ADAPTERS`], and discovery, the index, the command line and the
//! application pick it up from there. See `docs/adapters.md`.

use cam_core::adapter::Adapters;

/// Where two claim the same file or folder, the first one gets it.
pub const ADAPTERS: Adapters = Adapters(&[&cam_solidcam::SolidCam, &cam_files::AnyFile]);

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::ADAPTERS;

    /// Ids are stored in indexes, and names and extensions are compared as
    /// they are, so their form matters.
    #[test]
    fn adapters_are_well_formed() {
        let (mut ids, mut extensions) = (HashSet::new(), HashSet::new());
        for adapter in ADAPTERS.iter() {
            let id = adapter.id();
            assert!(ids.insert(id), "two adapters are called {id}");
            assert!(
                !id.is_empty()
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()),
                "{id:?} is not lower-case letters and digits"
            );
            assert!(!adapter.name().is_empty(), "{id} has no name");
            assert!(adapter.extractor_version() > 0, "{id}: versions start at 1");
            for e in adapter.file_extensions() {
                assert!(
                    !e.starts_with('.') && !e.contains(char::is_uppercase),
                    "{id}: {e}"
                );
                assert!(extensions.insert(e), "{id}: {e} is taken");
            }
            assert!(
                !adapter.takes_any_file() || adapter.file_extensions().is_empty(),
                "{id}: the user chooses its extensions"
            );
            assert!(
                !adapter.is_project_dir(&[]),
                "{id}: an empty folder is no project"
            );
            if let Some(live) = adapter.live() {
                assert!(!live.default_connection().is_empty(), "{id}");
            }
        }
        assert!(ADAPTERS.iter().filter(|a| a.takes_any_file()).count() <= 1);
    }
}
