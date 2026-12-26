//! Makes a shop to show CAM-workshop with: project files with made-up names,
//! an index of them, and a plan for its machines.
//!
//! ```powershell
//! cargo run -p cam-cli --example demo -- C:\Users\Public\CAM-demo
//! cargo run -p cam-app -- --db C:\Users\Public\CAM-demo\demo.db
//! ```
//!
//! The folder must be new or empty.

mod files;
mod mesh;
mod parts;
mod plan;
mod shapes;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result, bail};
use cam_adapters::ADAPTERS;
use cam_db::Database;
use cam_db::index::{self, IndexOptions};
use cam_db::settings::keys;

use parts::{FIXTURES, MACHINES, PARTS, TURNED};

fn main() -> Result<()> {
    let Some(folder) = std::env::args_os().nth(1).map(PathBuf::from) else {
        bail!("name the folder to make the demo in");
    };
    if fs::read_dir(&folder).is_ok_and(|mut files| files.next().is_some()) {
        bail!("{} is not empty", folder.display());
    }
    fs::create_dir_all(&folder).with_context(|| format!("cannot make {}", folder.display()))?;
    let folder = dunce::canonicalize(&folder)?;
    let jobs = folder.join("Jobs");
    write_projects(&jobs)?;

    let path = folder.join("demo.db");
    let mut db = Database::open(&path)?;
    settings(&db, &jobs)?;
    let options = IndexOptions::default();
    let cancel = AtomicBool::new(false);
    let summary = index::run(&mut db, ADAPTERS, &[jobs], &options, &cancel, |_| {})?;
    println!("{}", summary.message);
    if summary.errors > 0 {
        bail!("not every project could be read");
    }
    plan::fill(&mut db, chrono::Local::now().date_naive())?;
    println!("{}", path.display());
    Ok(())
}

fn write_projects(jobs: &Path) -> Result<()> {
    const DAY: u64 = 24 * 3600;
    let ago = |days: u64, minutes: u64| {
        SystemTime::now() - Duration::from_secs(days * DAY + minutes * 60)
    };
    for (n, part) in (0..).zip(PARTS) {
        let folder = jobs.join(part.folder);
        fs::create_dir_all(&folder)?;
        // Not all at the same time of the day.
        files::write(part, &folder, ago(part.days.into(), n * 53 % 420))?;
    }
    for (name, bore, length) in TURNED {
        let path = jobs.join(FIXTURES).join(format!("{name}.nc"));
        fs::write(&path, files::turned(name, bore, length))?;
        fs::File::options()
            .write(true)
            .open(&path)?
            .set_modified(ago(60, 95))?;
    }
    Ok(())
}

/// What a shop sets once.
fn settings(db: &Database, jobs: &Path) -> Result<()> {
    db.set_root_folders(&[jobs.display().to_string()])?;
    // The folder of a project is named after the customer.
    db.set_setting_json(keys::CUSTOMER_PATTERNS, &["seg:-2"])?;
    let machines = MACHINES.map(|(post, name)| (post.replace('_', " "), name.to_string()));
    db.set_aliases(keys::MACHINE_ALIASES, &machines)?;
    let mut scan = db.scan_settings()?;
    scan.discover.files = vec!["nc".into()];
    db.set_scan_settings(&scan)?;
    // The customer says as much as the folder; the material is worth a column.
    db.set_setting_json(keys::HIDDEN_COLUMNS, &["folder", "version", "post"])?;
    let order = ["name", "customer", "machine", "material", "axes", "ops"];
    db.set_setting_json(keys::RESULT_COLUMN_ORDER, &order)?;
    // The demo shows its own projects, not what is open on this computer.
    db.set_setting_bool(keys::SHOW_OPEN_PROJECT, false)?;
    Ok(())
}
