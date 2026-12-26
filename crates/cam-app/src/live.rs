//! The CAM systems running on this computer: how to reach each, and which
//! indexed project it has open.
//!
//! Works through the adapters' [`LiveCam`] port, so nothing here knows a
//! system by name.

use std::path::Path;

use cam_adapters::ADAPTERS;
use cam_core::adapter::{CamAdapter, LiveCam, SeenOpen};
use cam_db::{Database, ProjectRow};

use crate::settings::AppSettings;

/// A system that can be talked to, and how to reach it.
#[derive(Clone)]
pub struct Connection {
    pub adapter: &'static dyn CamAdapter,
    pub live: &'static dyn LiveCam,
    /// The settings' value for it ([`LiveCam`]).
    pub to: String,
}

impl Connection {
    pub fn new(
        adapter: &'static dyn CamAdapter,
        live: &'static dyn LiveCam,
        settings: &AppSettings,
    ) -> Self {
        let to = settings
            .connections
            .get(adapter.id())
            .cloned()
            .unwrap_or_else(|| live.default_connection().to_string());
        Connection { adapter, live, to }
    }
}

/// The adapters whose running system can be talked to on this computer.
pub fn adapters() -> impl Iterator<Item = (&'static dyn CamAdapter, &'static dyn LiveCam)> {
    ADAPTERS.iter().filter_map(|a| Some((a, a.live()?)))
}

/// Every system that can be talked to.
pub fn connections(settings: &AppSettings) -> Vec<Connection> {
    adapters()
        .map(|(adapter, live)| Connection::new(adapter, live, settings))
        .collect()
}

/// The system the project at `path` is of, if it can be talked to.
pub fn connection_for(path: &Path, settings: &AppSettings) -> Option<Connection> {
    let adapter = ADAPTERS.of_path(path)?;
    Some(Connection::new(adapter, adapter.live()?, settings))
}

/// What one system was seen to have open.
#[derive(Debug, Clone, PartialEq)]
pub struct Seen {
    /// [`CamAdapter::id`].
    pub system: &'static str,
    pub open: SeenOpen,
}

/// The project open in a CAM system.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenInCam {
    /// Name of the system to show.
    pub system: &'static str,
    pub name: String,
    /// The indexed projects it is: the one at the path the system gives (or
    /// the copy it holds open), else every project of that name, the latest
    /// modified first; empty when it is not indexed.
    pub ids: Vec<i64>,
    /// Where the system has it, and its machine, when it tells.
    pub path: Option<String>,
    pub machine: Option<String>,
}

/// The project open in the first system that has one, found in the index.
pub fn open_project(db: &Database, seen: &[Seen]) -> Option<OpenInCam> {
    seen.iter().find_map(|seen| {
        let adapter = ADAPTERS.by_id(seen.system)?;
        match &seen.open {
            SeenOpen::Project(project) => {
                let project = project.as_ref()?;
                let machine = Some(project.machine.clone()).filter(|m| !m.is_empty());
                Some(at_path(db, adapter, &project.path, machine))
            }
            SeenOpen::Documents(names) => {
                names.iter().find_map(|name| of_document(db, adapter, name))
            }
        }
    })
}

/// The indexed projects of `adapter`'s system named `name`, the latest
/// modified first.
fn named(db: &Database, adapter: &dyn CamAdapter, name: &str) -> Vec<ProjectRow> {
    db.projects_named(name)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|id| Some(db.project(id).ok()??.row))
        .filter(|row| row.system == adapter.id())
        .collect()
}

fn found(
    adapter: &dyn CamAdapter,
    rows: &[ProjectRow],
    name: String,
    path: Option<String>,
    machine: Option<String>,
) -> OpenInCam {
    OpenInCam {
        system: adapter.name(),
        // As indexed, whatever the case the system shows.
        name: rows.first().map_or(name, |r| r.project_name.clone()),
        ids: rows.iter().map(|r| r.id).collect(),
        path,
        machine,
    }
}

/// The indexed project at `path`, else those of its name; none when it is not
/// indexed (it is named all the same).
fn at_path(
    db: &Database,
    adapter: &dyn CamAdapter,
    path: &str,
    machine: Option<String>,
) -> OpenInCam {
    let stem = Path::new(path)
        .file_stem()
        .map_or_else(|| path.to_string(), |s| s.to_string_lossy().into_owned());
    let mut rows = named(db, adapter, &stem);
    if rows.iter().any(|r| is_at(path, &r.file_path)) {
        rows.retain(|r| is_at(path, &r.file_path));
    }
    found(adapter, &rows, stem, Some(path.to_string()), machine)
}

/// The indexed project an open document is, if any.
fn of_document(db: &Database, adapter: &dyn CamAdapter, name: &str) -> Option<OpenInCam> {
    let mut rows = named(db, adapter, name);
    if rows.is_empty() {
        return None;
    }
    let is_open = |r: &ProjectRow| {
        adapter
            .live()
            .is_some_and(|live| live.is_open_copy(Path::new(&r.file_path), name))
    };
    let open: Vec<i64> = rows.iter().filter(|r| is_open(r)).map(|r| r.id).collect();
    if !open.is_empty() {
        rows.retain(|r| open.contains(&r.id));
    }
    Some(found(adapter, &rows, name.to_string(), None, None))
}

/// A path for comparing: backslashes, no trailing one, lower case.
fn path_key(path: &str) -> String {
    path.replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

/// Whether the indexed project at `project` is the one a system has open at
/// `open`: the file itself, or the project folder of a file of that name
/// (`…\S1000\S1000.prz` → `…\S1000\S1000`).
fn is_at(open: &str, project: &str) -> bool {
    let open = path_key(open);
    let without_extension = open
        .rsplit_once('.')
        .filter(|(_, ext)| !ext.contains('\\'))
        .map_or(open.as_str(), |(stem, _)| stem);
    let project = path_key(project);
    project == open || project == without_extension
}

#[cfg(test)]
mod tests {
    use cam_core::adapter::OpenProject;
    use cam_core::model::CamProject;

    use super::*;

    #[test]
    fn the_project_at_a_path() {
        let open = r"d:\jobs\abc\ABC123456_005-REV-C.prz";
        assert!(
            is_at(open, r"D:\Jobs\ABC\ABC123456_005-REV-C"),
            "the folder of a file of that name, any case"
        );
        assert!(!is_at(open, r"D:\Jobs\ABC\Backup\ABC123456_005-REV-C"));
        assert!(is_at(
            "D:/Jobs/10018/10018-X20048A-00.prz",
            r"D:\Jobs\10018\10018-X20048A-00.prz"
        ));
    }

    #[test]
    fn finding_the_open_project() {
        let mut db = Database::open_in_memory().unwrap();
        let project = |path: &str, system: &str, modified: &str| CamProject {
            source_path: path.into(),
            project_name: "S1000".into(),
            system: system.into(),
            modified_date: modified.into(),
            ..CamProject::default()
        };
        let ids: Vec<i64> = db
            .upsert_projects(&[
                project(r"D:\a\S1000", "solidcam", "2024-01-01T00:00:00"),
                project(r"D:\b\S1000", "solidcam", "2024-02-01T00:00:00"),
                project(r"D:\c\S1000", "othercam", "2024-03-01T00:00:00"),
            ])
            .unwrap()
            .into_iter()
            .map(cam_db::UpsertOutcome::id)
            .collect();
        let seen = |open: SeenOpen| {
            [Seen {
                system: "solidcam",
                open,
            }]
        };
        let at = |path: &str| {
            let open = SeenOpen::Project(Some(OpenProject {
                path: path.into(),
                machine: "MILL-4X".into(),
            }));
            open_project(&db, &seen(open)).unwrap()
        };
        let open = at(r"D:\a\S1000.prz");
        assert_eq!((open.system, open.ids), ("SolidCAM", vec![ids[0]]));
        assert_eq!(open.machine.as_deref(), Some("MILL-4X"));
        assert_eq!(
            at(r"E:\S1000.prz").ids,
            [ids[1], ids[0]],
            "every copy of the system's own, the latest first"
        );
        let elsewhere = at(r"E:\S2000.prz");
        assert_eq!((elsewhere.name.as_str(), elsewhere.ids.len()), ("S2000", 0));

        let documents = SeenOpen::Documents(vec!["Part1".into(), "s1000".into()]);
        let open = open_project(&db, &seen(documents)).unwrap();
        assert_eq!((open.name.as_str(), open.ids.len()), ("S1000", 2));
        assert_eq!(open_project(&db, &seen(SeenOpen::Project(None))), None);
        assert_eq!(open_project(&db, &[]), None);
    }
}
