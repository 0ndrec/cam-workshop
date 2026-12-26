//! Compatibility with the index database written by the former Python version
//! (`fixtures/local/python_scan.db`, built from `test_data/`), and indexing of
//! `test_data/` into it. Skipped when the local fixtures are missing.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use cam_core::adapter::Adapters;
use cam_db::index::{self, IndexEvent, IndexOptions};
use cam_db::search::{Filters, SearchQuery, SortColumn};
use cam_db::{Database, ProjectRow, SCHEMA_VERSION};
use pretty_assertions::assert_eq;
use serde_json::Value;

const SOLIDCAM: Adapters = Adapters(&[&cam_solidcam::SolidCam]);

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A private copy of the Python database, opened (and so migrated) by the port.
fn open_copy() -> Option<(tempfile::TempDir, PathBuf, Database)> {
    let source = repo().join("fixtures/local/python_scan.db");
    if !source.is_file() || !repo().join("test_data").is_dir() {
        eprintln!("skipped: fixtures/local/python_scan.db or test_data/ missing");
        return None;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("projects.db");
    std::fs::copy(&source, &path).unwrap();
    let db = Database::open(&path).unwrap();
    Some((dir, path, db))
}

#[test]
fn python_database_migrates_without_loss() {
    let Some((_dir, path, db)) = open_copy() else {
        return;
    };
    assert_eq!(db.schema_version().unwrap(), SCHEMA_VERSION);
    assert!(
        PathBuf::from(format!("{}.bak-v2", path.display())).is_file(),
        "v2 backup"
    );

    let stats = db.statistics().unwrap();
    assert_eq!((stats.total_projects, stats.compressed_projects), (8, 3));
    assert_eq!(stats.total_operations, 234);
    let all = db.search(&SearchQuery::default()).unwrap();
    assert!(
        all.iter().all(|r| r.axes.is_none()),
        "v3 columns are empty until re-indexed"
    );
    assert!(all.iter().all(|r| r.system == "solidcam"));
    let first = &all[0];
    let tools = db.tools(first.id).unwrap();
    assert_ne!(tools, [] as [cam_db::ToolRow; 0]);
    assert!(
        tools.iter().all(|t| t.tool_type.is_empty()),
        "Python rows had no tool details"
    );
}

/// Search results equal the Python version's for 60 query/filter/sort
/// combinations: the same projects, in the same order of sort keys (ties may
/// be ordered differently; the port breaks them by id).
#[test]
fn search_matches_python_results() {
    let Some((_dir, _path, db)) = open_copy() else {
        return;
    };
    let reference = repo().join("fixtures/local/search_results.json");
    let cases: Vec<Value> =
        serde_json::from_str(&std::fs::read_to_string(reference).unwrap()).unwrap();
    assert_eq!(cases.len(), 60);
    let rows: BTreeMap<i64, ProjectRow> = db
        .search(&SearchQuery::default())
        .unwrap()
        .into_iter()
        .map(|r| (r.id, r))
        .collect();
    for case in &cases {
        let column = case["sort_column"].as_str().unwrap();
        let query = SearchQuery {
            text: case["query"].as_str().unwrap().into(),
            filters: serde_json::from_value::<Filters>(case["filters"].clone()).unwrap(),
            sort: SortColumn::from_column(column).unwrap(),
            descending: case["desc"].as_bool().unwrap(),
            limit: Some(5000),
        };
        let got: Vec<i64> = db.search(&query).unwrap().iter().map(|r| r.id).collect();
        let want: Vec<i64> = case["ids"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_i64().unwrap())
            .collect();
        let key = |id: &i64| {
            let r = &rows[id];
            match column {
                "project_name" => r.project_name.clone(),
                "file_size" => format!("{:020}", r.file_size),
                "modified_date" => r.modified_date.clone(),
                other => panic!("unexpected sort column {other}"),
            }
        };
        let mut got_set = got.clone();
        let mut want_set = want.clone();
        got_set.sort_unstable();
        want_set.sort_unstable();
        assert_eq!(got_set, want_set, "projects for {query:?}");
        assert_eq!(
            got.iter().map(key).collect::<Vec<_>>(),
            want.iter().map(key).collect::<Vec<_>>(),
            "order for {query:?}"
        );
    }
}

/// Re-indexing `test_data` into the Python database updates the existing rows
/// (same keys) rather than adding duplicates, fills the v3 details, fixes the
/// 5-axis flags; a second run skips the unchanged archives.
#[test]
fn reindex_into_python_database() {
    let Some((_dir, _path, mut db)) = open_copy() else {
        return;
    };
    // The samples the Python database was made from (later ones sit in
    // `test_data/undetected`).
    let roots =
        ["compressed_examples", "noncompressed_examples"].map(|d| repo().join("test_data").join(d));
    let cancel = AtomicBool::new(false);
    let mut events = 0;

    let first = index::run(
        &mut db,
        SOLIDCAM,
        &roots,
        &IndexOptions::default(),
        &cancel,
        |e| {
            events += 1;
            if let IndexEvent::Discovered { total, unchanged } = e {
                assert_eq!(
                    (total, unchanged),
                    (8, 0),
                    "Python rows are always re-extracted"
                );
            }
        },
    )
    .unwrap();
    println!("first run: {first:?}");
    assert!(events >= 2);
    assert_eq!(
        (first.found, first.added, first.updated, first.errors),
        (8, 0, 8, 0)
    );
    assert!(!first.cancelled);

    let rows = db.search(&SearchQuery::default()).unwrap();
    assert_eq!(rows.len(), 8);
    assert!(rows.iter().all(|r| r.axes.is_some()));
    let five_axis = db
        .search(&SearchQuery {
            filters: Filters {
                has_5axis: Some(true),
                ..Filters::default()
            },
            ..SearchQuery::default()
        })
        .unwrap();
    assert_eq!(five_axis.len(), 3, "only the three .prz jobs are 5-axis");
    let tools = db.tools(rows[0].id).unwrap();
    assert!(
        tools.iter().any(|t| !t.tool_type.is_empty()),
        "tool details are stored"
    );

    let second = index::run(
        &mut db,
        SOLIDCAM,
        &roots,
        &IndexOptions::default(),
        &cancel,
        |_| {},
    )
    .unwrap();
    println!("second run: {second:?}");
    assert_eq!((second.unchanged, second.updated, second.added), (3, 5, 0));
    let scans = db.recent_scans(5).unwrap();
    assert_eq!(scans[0].found, 8);
    assert!(scans[0].message.starts_with("Scan complete"));
}

#[test]
fn cancelled_scan_writes_nothing_new() {
    let Some((_dir, _path, mut db)) = open_copy() else {
        return;
    };
    let cancel = AtomicBool::new(true);
    let summary = index::run(
        &mut db,
        SOLIDCAM,
        &[repo().join("test_data")],
        &IndexOptions { force: true },
        &cancel,
        |_| {},
    )
    .unwrap();
    assert!(summary.cancelled);
    assert_eq!(summary.added + summary.updated, 0);
    assert_eq!(db.recent_scans(1).unwrap()[0].message, "Cancelled by user");
}
