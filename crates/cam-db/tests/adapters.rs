//! Projects of several CAM systems in one index: SolidCAM's next to those of
//! a second, made-up one, which shows that nothing but the adapter is needed,
//! and files of no system.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use cam_core::adapter::{Adapters, CamAdapter};
use cam_core::extract::{ExtractError, ExtractOptions};
use cam_core::model::{CamProject, OperationData, ToolData};
use cam_db::Database;
use cam_db::index::{IndexOptions, IndexSummary, run};
use cam_db::search::{Filters, SearchQuery};
use pretty_assertions::assert_eq;

/// Projects are text files `*.tcam`: the machine, then a tool per line.
struct TextCam;

/// Raised by the test to stand for a release with new reading rules.
static VERSION: AtomicU32 = AtomicU32::new(1);

impl CamAdapter for TextCam {
    fn id(&self) -> &'static str {
        "textcam"
    }

    fn name(&self) -> &'static str {
        "TextCAM"
    }

    fn file_extensions(&self) -> &'static [&'static str] {
        &["tcam"]
    }

    fn is_project_dir(&self, _: &[String]) -> bool {
        false
    }

    fn extractor_version(&self) -> u32 {
        VERSION.load(Ordering::Relaxed)
    }

    fn read(
        &self,
        path: &Path,
        project: &mut CamProject,
        _: &ExtractOptions,
    ) -> Result<(), ExtractError> {
        let text = std::fs::read_to_string(path)?;
        let mut lines = text.lines();
        project.cam_version = "TextCAM 7".into();
        project.machine = lines.next().unwrap_or_default().into();
        for (number, name) in (1..).zip(lines) {
            project.tools.push(ToolData {
                tool_number: number,
                name: name.into(),
                ..ToolData::default()
            });
            project.operations.insert(
                format!("use {name}"),
                OperationData {
                    job_name: format!("use {name}"),
                    tool_number: Some(number),
                    ..OperationData::default()
                },
            );
        }
        Ok(())
    }
}

const SOLIDCAM_ONLY: Adapters = Adapters(&[&cam_solidcam::SolidCam]);
const BOTH: Adapters = Adapters(&[&cam_solidcam::SolidCam, &TextCam]);

fn scan(db: &mut Database, adapters: Adapters, root: &Path) -> IndexSummary {
    run(
        db,
        adapters,
        &[root.to_path_buf()],
        &IndexOptions::default(),
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap()
}

/// An archive with nothing in it: enough for a SolidCAM project.
const EMPTY_ZIP: &[u8] = b"PK\x05\x06\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0";

#[test]
fn two_systems_in_one_index() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.prz"), EMPTY_ZIP).unwrap();
    std::fs::write(dir.path().join("b.TCAM"), "TEXT MILL\nFIN 6\nDRILL 5").unwrap();
    let mut db = Database::open_in_memory().unwrap();

    // Without its adapter, a system's projects are not found.
    let first = scan(&mut db, SOLIDCAM_ONLY, dir.path());
    assert_eq!((first.found, first.added, first.errors), (1, 1, 0));

    let second = scan(&mut db, BOTH, dir.path());
    assert_eq!((second.found, second.added, second.unchanged), (2, 1, 1));
    assert_eq!(
        db.filter_options().unwrap().systems,
        ["solidcam", "textcam"]
    );

    let of = |system: &str| {
        db.search(&SearchQuery {
            filters: Filters {
                system: Some(system.into()),
                ..Filters::default()
            },
            ..SearchQuery::default()
        })
        .unwrap()
    };
    let [solid] = &*of("solidcam") else {
        panic!("one SolidCAM project")
    };
    assert_eq!(solid.project_name, "a");
    let [text] = &*of("textcam") else {
        panic!("one TextCAM project")
    };
    assert_eq!(
        (
            text.project_name.as_str(),
            text.machine.as_str(),
            text.cam_version.as_str(),
            text.total_operations
        ),
        ("b", "TEXT MILL", "TextCAM 7", Some(2))
    );
    assert_eq!(db.tools(text.id).unwrap()[1].name, "DRILL 5");

    // New rules of one adapter read that system's projects again, not the
    // others.
    VERSION.store(2, Ordering::Relaxed);
    let third = scan(&mut db, BOTH, dir.path());
    assert_eq!((third.updated, third.unchanged), (1, 1), "{third:?}");
    let fourth = scan(&mut db, BOTH, dir.path());
    assert_eq!((fourth.updated, fourth.unchanged), (0, 2), "{fourth:?}");
}

/// Files the user chose are projects next to those of a CAM system. What is
/// not read of them is unknown, not zero.
#[test]
fn files_of_no_system() {
    const ADAPTERS: Adapters = Adapters(&[&cam_solidcam::SolidCam, &cam_files::AnyFile]);

    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.prz"), EMPTY_ZIP).unwrap();
    std::fs::write(
        dir.path().join("Plate.nc"),
        "%\nO1000 (PLATE 12-34)\nT1 M6 (6MM ENDMILL)\nG0 Z-5.\nM30\n",
    )
    .unwrap();
    std::fs::write(dir.path().join("Plate.pdf"), b"%PDF-1.7\n\0").unwrap();
    std::fs::write(dir.path().join("notes.txt"), "x").unwrap();
    let mut db = Database::open_in_memory().unwrap();
    let look_for = |db: &Database, files: &[&str]| {
        let mut scan = db.scan_settings().unwrap();
        scan.discover.files = files.iter().map(std::string::ToString::to_string).collect();
        scan.prune_missing = true;
        db.set_scan_settings(&scan).unwrap();
    };

    // Unless they are asked for, other files are not projects.
    assert_eq!(scan(&mut db, ADAPTERS, dir.path()).found, 1);

    look_for(&db, &["nc", "pdf"]);
    let all = scan(&mut db, ADAPTERS, dir.path());
    assert_eq!((all.found, all.added, all.unchanged), (3, 2, 1));
    assert_eq!(scan(&mut db, ADAPTERS, dir.path()).unchanged, 3);

    let search = |db: &Database, text: &str| {
        db.search(&SearchQuery {
            text: text.into(),
            ..SearchQuery::default()
        })
        .unwrap()
    };
    let [program] = &*search(&db, "plate 12-34") else {
        panic!("one program has this comment")
    };
    assert_eq!(
        (program.project_name.as_str(), program.cam_version.as_str()),
        ("Plate", "NC file")
    );
    assert!(program.is_plain_file() && !program.is_compressed);
    assert_eq!((program.total_operations, program.axes), (None, None));
    let [archive] = &*search(&db, "a") else {
        panic!("one project is called a")
    };
    assert!(!archive.is_plain_file());

    // The plan knows neither the time nor the tools.
    let facts = db.project_facts(&program.file_path).unwrap().unwrap();
    assert_eq!((facts.cycle, facts.tools), (None, None));
    let mut csv = Vec::new();
    cam_db::export::write_csv(std::slice::from_ref(program), &mut csv).unwrap();
    let csv = String::from_utf8(csv).unwrap();
    assert!(csv.trim_end().ends_with(",NC file,,,,,,,No,,file"), "{csv}");
    assert_eq!(
        db.filter_options().unwrap().versions,
        ["NC file", "PDF file"]
    );

    // Not wanted any more: gone with the next scan, the archive stays.
    look_for(&db, &["pdf"]);
    let fewer = scan(&mut db, ADAPTERS, dir.path());
    assert_eq!((fewer.found, fewer.removed), (2, 1));
}
