//! End-to-end: index `test_data/` into a temporary database with the binary,
//! then search and show. Skipped when `test_data/` is missing.

use std::path::PathBuf;
use std::process::Command;

fn cam_cli(db: &std::path::Path, args: &[&str]) -> (bool, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_cam-cli"))
        .arg("--db")
        .arg(db)
        .args(args)
        .output()
        .expect("run cam-cli");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// The number right before `what` in `text` (`25 found` → 25).
fn number_before(text: &str, what: &str) -> Option<usize> {
    let at = text.find(what)?;
    text[..at]
        .rsplit(|c: char| !c.is_ascii_digit())
        .next()?
        .parse()
        .ok()
}

#[test]
fn scan_search_show() {
    let test_data = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../test_data");
    if !test_data.is_dir() {
        eprintln!("skipped: test_data/ missing");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("index.db");

    let (ok, out, err) = cam_cli(&db, &["scan", test_data.to_str().unwrap(), "--remember"]);
    assert!(ok, "{err}");
    // Every project found is added (the samples grow: no fixed count).
    let found = number_before(&out, " found").unwrap_or(0);
    assert!(found >= 8, "{out}");
    assert!(
        out.contains(&format!("{found} found, {found} added")),
        "{out}"
    );

    // The largest 5-axis project (no sample is named here: customer data).
    let json = |args: &[&str]| -> Vec<serde_json::Value> {
        let (ok, out, err) = cam_cli(&db, args);
        assert!(ok, "{err}");
        serde_json::from_str(&out).unwrap()
    };
    let all = json(&["search", "--json"]);
    assert_eq!(all.len(), found);
    let five = json(&[
        "search",
        "--five-axis",
        "--sort",
        "size",
        "--desc",
        "--json",
    ]);
    assert!(!five.is_empty() && five.len() < all.len());
    assert!(five.iter().all(|r| r["axes"] == 5), "{five:?}");
    assert_eq!(
        five.len(),
        all.iter().filter(|r| r["has_5axis"] == true).count()
    );
    let size = |r: &serde_json::Value| r["file_size"].as_i64().unwrap();
    assert!(five.windows(2).all(|w| size(&w[0]) >= size(&w[1])));

    let project = &five[0];
    let name = project["project_name"].as_str().unwrap();
    let rows = json(&["search", name, "--json"]);
    assert!(rows.iter().any(|r| r["id"] == project["id"]), "{name}");

    let id = project["id"].as_i64().unwrap().to_string();
    let (ok, out, _) = cam_cli(&db, &["show", &id]);
    assert!(ok);
    let post = project["post_processor"].as_str().unwrap();
    let operations = format!("Operations ({})", project["total_operations"]);
    assert!(
        !post.is_empty() && out.contains(post) && out.contains(&operations),
        "{out}"
    );
    // Its tool table is listed.
    assert!(
        out.contains("Tools (") && !out.contains("Tools (0)"),
        "{out}"
    );

    // The saved root folder is used when no folder is given; nothing changed.
    let (ok, out, err) = cam_cli(&db, &["scan"]);
    assert!(ok, "{err}");
    assert!(
        out.contains(" 0 added") && out.contains(" 0 with errors"),
        "{out}"
    );
    assert!(
        number_before(&out, " unchanged").is_some_and(|n| n > 0),
        "{out}"
    );

    let (ok, _, err) = cam_cli(&db, &["db", "clear"]);
    assert!(!ok && err.contains("--yes"));
}

/// A file of no CAM system, found because the settings ask for its extension.
#[test]
fn plain_files() {
    let dir = tempfile::tempdir().unwrap();
    let jobs = dir.path().join("jobs");
    std::fs::create_dir(&jobs).unwrap();
    std::fs::write(jobs.join("Plate.nc"), "O1000 (PLATE 12-34)\nT1 M6\nM30\n").unwrap();
    let path = dir.path().join("index.db");
    let db = cam_db::Database::open(&path).unwrap();
    db.set_setting_json(cam_db::settings::keys::SCAN_FILES, &["nc"])
        .unwrap();
    drop(db);

    let (ok, out, err) = cam_cli(&path, &["scan", jobs.to_str().unwrap()]);
    assert!(ok && out.contains("1 found, 1 added"), "{out}{err}");
    let (ok, out, err) = cam_cli(&path, &["show", "1"]);
    assert!(ok, "{err}");
    assert!(
        out.contains("NC file") && out.contains("PLATE 12-34"),
        "{out}"
    );
    assert!(!out.contains("Tools (0)"), "{out}");
    let file = jobs.join("Plate.nc");
    let (ok, out, err) = cam_cli(&path, &["extract", file.to_str().unwrap()]);
    assert!(ok, "{err}");
    assert!(
        out.contains("PLATE 12-34") && !out.contains("operations"),
        "{out}"
    );
    let (ok, _, err) = cam_cli(&path, &["sheet", "1", "--html"]);
    assert!(
        !ok && err.contains("tools are read from CAM projects only"),
        "{err}"
    );
}
