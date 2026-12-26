//! Database behaviour on synthetic projects.

#![expect(clippy::float_cmp, reason = "numbers come back as they were stored")]

use std::path::{Path, PathBuf};

use cam_core::adapter::Adapters;
use cam_core::model::{CamProject, OperationData, RotaryAxes, ToolData, ToolSource};
use cam_db::search::{Filters, SearchQuery, SortColumn, fts_query};
use cam_db::settings::keys;
use cam_db::{Database, Detail, SCHEMA_VERSION, UpsertOutcome};
use pretty_assertions::assert_eq;

fn project(path: &str, name: &str, machine: &str, size: u64) -> CamProject {
    let mut p = CamProject {
        source_path: path.into(),
        project_name: name.into(),
        machine: machine.into(),
        post_processor: machine.replace(' ', "_"),
        system: "solidcam".into(),
        cam_version: "SolidCAM 2024SP3".into(),
        is_compressed: Path::new(path).extension().is_some_and(|e| e == "prz"),
        file_size: size,
        modified_date: "2024-05-01T10:00:00".into(),
        cad_files: vec![format!("{name}.SLDPRT")],
        ja_folders: vec!["JA00001".into()],
        target_stl: Some("target.stl".into()),
        tools: vec![ToolData {
            tool_number: 7,
            diameter: 6.0,
            name: "END MILL 6".into(),
            tool_type: "END MILL".into(),
            holder: "BT40".into(),
            corner_radius: 0.5,
            flutes: 3,
            source: ToolSource::Tlp,
            ..ToolData::default()
        }],
        ..CamProject::default()
    };
    p.operations.insert(
        "F_contour1".into(),
        OperationData {
            job_name: "F_contour1".into(),
            time_total: "0:02:18".into(),
            length_total: 1124.11,
            bbox_min: [-1.0, 2.0, -3.5],
            bbox_max: [4.0, 5.0, 6.0],
            ..OperationData::default()
        },
    );
    p
}

#[test]
fn fresh_database_has_current_schema() {
    let db = Database::open_in_memory().unwrap();
    assert_eq!(db.schema_version().unwrap(), SCHEMA_VERSION);
    assert_eq!(db.statistics().unwrap().total_projects, 0);
}

#[test]
fn upsert_round_trip() {
    let mut db = Database::open_in_memory().unwrap();
    let mut a = project(r"C:\jobs\nasa\a.prz", "a", "HAAS 5X", 100);
    a.rotary_axes = RotaryAxes {
        a: true,
        b: true,
        c: false,
    };
    a.has_5axis = true;
    let b = project(r"C:\jobs\acme\b", "b", "DOOSAN DNM", 50);

    let first = db.upsert_projects(&[a.clone(), b.clone()]).unwrap();
    assert!(matches!(
        first[..],
        [UpsertOutcome::Inserted(_), UpsertOutcome::Inserted(_)]
    ));
    let again = db.upsert_projects(&[a.clone()]).unwrap();
    assert_eq!(again, [UpsertOutcome::Updated(first[0].id())]);

    let id = db.project_id(&a.source_path).unwrap().unwrap();
    assert_eq!(db.projects_named("A").unwrap(), [id], "any case");
    assert_eq!(db.projects_named("c").unwrap(), [] as [i64; 0]);
    let details = db.project(id).unwrap().unwrap();
    assert_eq!(details.row.machine, "HAAS 5X");
    assert_eq!(details.row.axes, Some(5));
    assert!(details.row.has_5axis);
    assert_eq!(details.rotary_axes, "AB");
    assert_eq!(details.cad_files, ["a.SLDPRT"]);
    assert_eq!(details.row.target_stl, "target.stl");

    let tools = db.tools(id).unwrap();
    assert_eq!(tools.len(), 1, "update replaces tools instead of appending");
    assert_eq!(
        (tools[0].tool_type.as_str(), tools[0].flutes),
        ("END MILL", Some(3))
    );
    let ops = db.operations(id).unwrap();
    assert_eq!(ops.len(), 1);
    assert_eq!(ops[0].bbox_min, [-1.0, 2.0, -3.5]);

    let stats = db.statistics().unwrap();
    assert_eq!(
        (
            stats.total_projects,
            stats.compressed_projects,
            stats.five_axis_projects
        ),
        (2, 1, 1)
    );
    assert_eq!(
        db.filter_options().unwrap().machines,
        ["DOOSAN DNM", "HAAS 5X"]
    );

    assert_eq!(
        db.delete_projects(std::slice::from_ref(&b.source_path))
            .unwrap(),
        1
    );
    assert_eq!(db.statistics().unwrap().total_projects, 1);
}

/// Part file and program data (schema v4) are stored and read back; lengths
/// the sources do not give are NULL.
#[test]
fn part_and_program_data_round_trip() {
    let mut db = Database::open_in_memory().unwrap();
    let mut p = project(r"C:\jobs\acme\s.prz", "s", "DOOSAN", 10);
    p.model_path = r"C:\Solidcam_jobs\ACME\s.SLDPRT".into();
    p.units = "mm".into();
    p.stock_size = Some([50.0, 40.0, 30.5]);
    p.setups = vec!["Setup".into(), "SIDE 2".into()];
    let op = p.operations.get_mut("F_contour1").unwrap();
    op.setup = "SIDE 2".into();
    op.kind = "PROFILE".into();
    op.tool_number = Some(7);
    op.min_z = Some(-25.5);
    op.spindle = Some(5570);
    let t = &mut p.tools[0];
    t.cutting_length = 24.0;
    t.total_length = 80.0;
    t.uses = Some(1);
    t.min_z = Some(-25.5);
    db.upsert_projects(&[p.clone()]).unwrap();

    let id = db.project_id(&p.source_path).unwrap().unwrap();
    let details = db.project(id).unwrap().unwrap();
    assert_eq!(details.model_path, p.model_path);
    assert_eq!(details.units, "mm");
    assert_eq!(details.stock_size, Some([50.0, 40.0, 30.5]));
    assert_eq!(details.part_size, None);
    assert_eq!(details.setups, ["Setup", "SIDE 2"]);
    let op = &db.operations(id).unwrap()[0];
    assert_eq!(
        (
            op.setup.as_str(),
            op.kind.as_str(),
            op.tool_number,
            op.min_z,
            op.spindle
        ),
        ("SIDE 2", "PROFILE", Some(7), Some(-25.5), Some(5570))
    );
    let t = &db.tools(id).unwrap()[0];
    assert_eq!(
        (
            t.cutting_length,
            t.total_length,
            t.stick_out,
            t.uses,
            t.min_z
        ),
        (Some(24.0), Some(80.0), None, Some(1), Some(-25.5))
    );
}

#[test]
fn search_text_filters_and_sort() {
    let mut db = Database::open_in_memory().unwrap();
    db.upsert_projects(&[
        project("p1.prz", "10012-X20034A", "HAAS 5X AB", 600),
        project("p2.prz", "10018-X20048A", "HAAS UMC500", 70),
        project("p3", "S100000001", "DOOSAN DNM-4500", 30),
    ])
    .unwrap();
    let names = |q: &SearchQuery| -> Vec<String> {
        db.search(q)
            .unwrap()
            .into_iter()
            .map(|r| r.project_name)
            .collect()
    };
    let text = |t: &str| SearchQuery {
        text: t.into(),
        ..SearchQuery::default()
    };

    assert_eq!(names(&text("1001")), ["10012-X20034A", "10018-X20048A"]);
    assert_eq!(names(&text("haas umc")), ["10018-X20048A"]);
    assert_eq!(
        names(&text("OR NEAR")),
        Vec::<String>::new(),
        "FTS keywords are plain words"
    );
    assert_eq!(names(&text("...")).len(), 3, "no words = no text condition");

    let filtered = SearchQuery {
        filters: Filters {
            machine: Some("haas".into()),
            is_compressed: Some(true),
            ..Filters::default()
        },
        sort: SortColumn::FileSize,
        descending: true,
        ..SearchQuery::default()
    };
    assert_eq!(names(&filtered), ["10012-X20034A", "10018-X20048A"]);
    let wildcard = SearchQuery {
        filters: Filters {
            machine: Some("%".into()),
            ..Filters::default()
        },
        ..SearchQuery::default()
    };
    assert!(
        names(&wildcard).is_empty(),
        "% in a filter is a literal character"
    );
    let limited = SearchQuery {
        limit: Some(1),
        sort: SortColumn::FileSize,
        ..SearchQuery::default()
    };
    assert_eq!(names(&limited), ["S100000001"]);
}

#[test]
fn settings_and_history() {
    let mut db = Database::open_in_memory().unwrap();
    db.set_root_folders(&["D:\\jobs".into()]).unwrap();
    assert_eq!(db.root_folders().unwrap(), ["D:\\jobs"]);
    db.set_setting_bool(keys::SOLIDCAM_ENABLED, true).unwrap();
    assert_eq!(db.setting_bool(keys::SOLIDCAM_ENABLED).unwrap(), Some(true));
    db.set_setting(keys::SOLIDCAM_USE_API_FOR_OPEN, "yes")
        .unwrap();
    assert_eq!(
        db.setting_bool(keys::SOLIDCAM_USE_API_FOR_OPEN).unwrap(),
        Some(true)
    );
    assert_eq!(db.setting(keys::THEME_MODE).unwrap(), None);

    db.set_setting_json(keys::CUSTOMER_PATTERNS, &["seg:2", "regex:("])
        .unwrap();
    db.set_setting(keys::FIELD_PATTERNS, r#"{"material": ["after:material:"]}"#)
        .unwrap();
    let (options, errors) = db.extract_options().unwrap();
    assert_eq!(errors.len(), 1, "invalid pattern lines are reported");
    assert_eq!(
        options
            .customer
            .customer_name("D:/jobs/nasa/x.prz")
            .as_deref(),
        Some("Nasa")
    );
    assert_eq!(options.fields.material.len(), 1);

    let id = db.start_scan("D:\\jobs").unwrap();
    db.finish_scan(&cam_db::settings::ScanRecord {
        id,
        found: 3,
        added: 2,
        message: "ok".into(),
        ..Default::default()
    })
    .unwrap();
    let scans = db.recent_scans(10).unwrap();
    assert_eq!(
        (scans[0].found, scans[0].added, scans[0].message.as_str()),
        (3, 2, "ok")
    );
    assert!(scans[0].finished_at.is_some());

    db.upsert_projects(&[project("x.prz", "x", "HAAS", 1)])
        .unwrap();
    db.clear_index().unwrap();
    assert_eq!(db.statistics().unwrap().total_projects, 0);
    assert_eq!(
        db.recent_scans(10).unwrap(),
        [] as [cam_db::settings::ScanRecord; 0]
    );
    assert_eq!(
        db.root_folders().unwrap(),
        ["D:\\jobs"],
        "clear_index keeps settings"
    );
    assert_eq!(db.schema_version().unwrap(), SCHEMA_VERSION);
}

#[test]
fn customer_patterns_apply_without_rescan() {
    let mut db = Database::open_in_memory().unwrap();
    db.upsert_projects(&[
        project(r"D:\jobs\nasa\a.prz", "a", "HAAS", 1),
        project(r"D:\jobs\ACME\b.prz", "b", "HAAS", 1),
    ])
    .unwrap();
    let (patterns, _) = cam_core::patterns::PatternSet::parse(&["seg:2"]);
    assert_eq!(
        db.apply_customer_names(&patterns, &cam_core::extract::Aliases::default())
            .unwrap(),
        2
    );
    let customers: Vec<String> = db
        .search(&SearchQuery::default())
        .unwrap()
        .into_iter()
        .map(|r| r.customer)
        .collect();
    assert_eq!(customers, ["Nasa", "ACME"]);
    assert_eq!(
        db.apply_customer_names(&patterns, &cam_core::extract::Aliases::default())
            .unwrap(),
        0,
        "nothing changes the second time"
    );
    let by_customer = db
        .search(&SearchQuery {
            text: "nasa".into(),
            ..SearchQuery::default()
        })
        .unwrap();
    assert_eq!(by_customer.len(), 1, "the FTS index follows the update");
}

#[test]
fn file_database_is_created_with_wal() {
    let dir = tempfile::tempdir().unwrap();
    let path: PathBuf = dir.path().join("nested").join("projects.db");
    let db = Database::open(&path).unwrap();
    assert!(path.is_file());
    assert_eq!(db.path(), Some(path.as_path()));
    assert!(
        !PathBuf::from(format!("{}.bak-v2", path.display())).exists(),
        "no backup for a new database"
    );
}

/// FTS escaping matches the Python version's word splitting (it emitted
/// unquoted `word*` terms; the port quotes them).
#[test]
fn fts_words_match_reference() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/python/fmt.json");
    let fx: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    for case in fx["escape_fts"].as_array().unwrap() {
        let q = case["q"].as_str().unwrap();
        let want = case["expected"].as_str().unwrap();
        let got = fts_query(q).unwrap_or_default().replace('"', "");
        assert_eq!(got, want, "fts_query({q:?})");
    }
}

#[test]
fn scan_settings_and_aliases_round_trip() {
    use cam_core::scan::DiscoverOptions;
    use cam_db::settings::ScanSettings;

    let db = Database::open_in_memory().unwrap();
    let defaults = db.scan_settings().unwrap();
    assert_eq!(defaults, ScanSettings::default());
    assert!(defaults.discover.archives && defaults.discover.folders);

    let custom = ScanSettings {
        discover: DiscoverOptions {
            exclude: vec!["*backup*".into(), "~*".into()],
            max_depth: Some(4),
            archives: true,
            folders: false,
            files: vec!["nc".into()],
        },
        threads: 2,
        prune_missing: true,
        on_startup: true,
        watch: true,
    };
    db.set_scan_settings(&custom).unwrap();
    assert_eq!(db.scan_settings().unwrap(), custom);

    db.set_aliases(
        keys::MACHINE_ALIASES,
        &[("HAAS 5X AB 1".into(), "Haas UMC #2".into())],
    )
    .unwrap();
    let (options, _) = db.extract_options().unwrap();
    assert_eq!(options.machine_aliases.apply("haas 5x ab 1"), "Haas UMC #2");
    assert!(options.customer_aliases.is_empty());
}

#[test]
fn aliases_rename_indexed_projects() {
    use cam_core::extract::Aliases;

    let mut db = Database::open_in_memory().unwrap();
    db.upsert_projects(&[
        project(r"D:\jobs\nasa\a.prz", "a", "HAAS 5X AB 1", 1),
        project(r"D:\jobs\nasa\b.prz", "b", "DOOSAN", 1),
    ])
    .unwrap();
    let machines = Aliases::new([("haas 5x ab 1", "Haas UMC #2")]);
    assert_eq!(db.apply_machine_aliases(&machines).unwrap(), 1);
    assert_eq!(
        db.detail_counts(Detail::Machine).unwrap(),
        [("DOOSAN".to_string(), 1), ("Haas UMC #2".to_string(), 1)]
    );
    let hits = db
        .search(&SearchQuery {
            text: "umc".into(),
            ..SearchQuery::default()
        })
        .unwrap();
    assert_eq!(hits.len(), 1, "search finds the new name");

    let (patterns, _) = cam_core::patterns::PatternSet::parse(&["seg:-2"]);
    let customers = Aliases::new([("Nasa", "NASA Goddard")]);
    assert_eq!(db.apply_customer_names(&patterns, &customers).unwrap(), 2);
    assert_eq!(
        db.detail_counts(Detail::Customer).unwrap(),
        [("NASA Goddard".to_string(), 2)]
    );
    assert_eq!(db.project_paths(10).unwrap().len(), 2);
    assert_eq!(db.field_samples(1).unwrap().len(), 1);
}

/// Projects that disappear or become excluded leave the index when the
/// setting is on, and never because a root is unreachable.
#[test]
fn scans_remove_projects_that_are_gone() {
    use std::sync::atomic::AtomicBool;

    use cam_core::scan::DiscoverOptions;
    use cam_db::index::{IndexOptions, run};
    use cam_db::settings::ScanSettings;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("jobs");
    for name in ["acme/part1", "acme/part2", "Backup/part3"] {
        let project = root.join(name);
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(project.join("Version.info"), "SolidCAM 2024").unwrap();
    }
    let mut db = Database::open(dir.path().join("index.db")).unwrap();
    let scan = |db: &mut Database, roots: &[PathBuf]| {
        run(
            db,
            Adapters(&[&cam_solidcam::SolidCam]),
            roots,
            &IndexOptions::default(),
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap()
    };
    let roots = vec![root.clone()];
    assert_eq!(scan(&mut db, &roots).found, 3);

    // Off by default: a deleted project stays.
    std::fs::remove_dir_all(root.join("acme/part2")).unwrap();
    assert_eq!(scan(&mut db, &roots).removed, 0);
    assert_eq!(db.statistics().unwrap().total_projects, 3);

    db.set_scan_settings(&ScanSettings {
        discover: DiscoverOptions {
            exclude: vec!["backup".into()],
            ..DiscoverOptions::default()
        },
        prune_missing: true,
        threads: 2,
        ..ScanSettings::default()
    })
    .unwrap();
    let summary = scan(&mut db, &roots);
    assert_eq!((summary.found, summary.removed), (1, 2), "{summary:?}");
    assert!(summary.message.contains("2 removed"));
    assert_eq!(db.statistics().unwrap().total_projects, 1);

    // An unreachable root removes nothing.
    std::fs::rename(&root, dir.path().join("offline")).unwrap();
    assert_eq!(scan(&mut db, &roots).removed, 0);
    assert_eq!(db.statistics().unwrap().total_projects, 1);
}
