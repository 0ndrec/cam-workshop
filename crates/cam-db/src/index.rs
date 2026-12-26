//! The scan pipeline: discover projects, extract them in parallel and write
//! them to the index in batches.
//!
//! ```text
//! discover (rayon, per directory level)
//!   └─ skip files whose size, date and extractor version are unchanged
//!        └─ extract (rayon, per project) ──channel──▶ batched upserts (one transaction per batch)
//! ```
//!
//! Progress is reported at most every [`PROGRESS_INTERVAL`]; cancellation is
//! checked before every project and leaves the index consistent (everything
//! extracted so far is written).
//!
//! Projects are found and read by the adapters given to [`run`]; the index
//! keeps which one read each, and with which version of its rules.
//!
//! The scan settings stored in the index apply: exclusions, depth, archives
//! and folders, the number of reader threads, and whether projects that are
//! gone (or now excluded) are removed afterwards.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use cam_core::adapter::Adapters;
use cam_core::extract::{ExtractOptions, extract_as, file_stamp};
use cam_core::model::{CamProject, ScanProgress};
use cam_core::scan::{self, Found};
use rayon::prelude::*;

use crate::db::Database;
use crate::error::Result;
use crate::projects::{Stamp, UpsertOutcome};
use crate::settings::ScanRecord;

/// Projects written per transaction.
const BATCH_SIZE: usize = 32;
/// Minimum time between two progress events.
pub const PROGRESS_INTERVAL: Duration = Duration::from_millis(50);

/// How to index.
#[derive(Debug, Clone, Default)]
pub struct IndexOptions {
    /// Re-extract every project, even unchanged ones (e.g. after changing
    /// extraction patterns).
    pub force: bool,
}

/// What happens during a scan.
#[derive(Debug, Clone)]
pub enum IndexEvent {
    /// Discovery finished: `total` projects to extract, `unchanged` skipped.
    Discovered {
        /// Projects to extract.
        total: usize,
        /// Projects that are as the index has them.
        unchanged: usize,
    },
    /// How far it is; at most every [`PROGRESS_INTERVAL`].
    Progress(ScanProgress),
}

/// What a scan did.
#[derive(Debug, Clone, Default)]
pub struct IndexSummary {
    /// Its [`ScanRecord`].
    pub scan_id: i64,
    /// Projects found.
    pub found: usize,
    /// Projects that are new in the index.
    pub added: usize,
    /// Projects that replaced what the index had.
    pub updated: usize,
    /// Projects that are as the index has them.
    pub unchanged: usize,
    /// Projects whose extraction failed (they are still indexed with the error).
    pub errors: usize,
    /// It was stopped before its end.
    pub cancelled: bool,
    /// How long it took.
    pub elapsed: Duration,
    /// Projects removed because their files are gone or now excluded.
    pub removed: usize,
    /// The same in a sentence.
    pub message: String,
}

/// Run `work` on `pool`, or on the global pool.
fn install<T: Send>(pool: Option<&rayon::ThreadPool>, work: impl FnOnce() -> T + Send) -> T {
    match pool {
        Some(pool) => pool.install(work),
        None => work(),
    }
}

/// Scan `roots` into `db` for the projects of `adapters`. `on_event` runs on
/// the calling thread.
///
/// # Errors
///
/// If the database cannot be read or written, or the scan threads do not start. A project that
/// cannot be read is no error: it is indexed with the reason.
pub fn run(
    db: &mut Database,
    adapters: Adapters,
    roots: &[PathBuf],
    options: &IndexOptions,
    cancel: &AtomicBool,
    mut on_event: impl FnMut(IndexEvent),
) -> Result<IndexSummary> {
    let started = Instant::now();
    let label = roots
        .iter()
        .map(|r| r.display().to_string())
        .collect::<Vec<_>>()
        .join("; ");
    let mut summary = IndexSummary {
        scan_id: db.start_scan(&label)?,
        ..IndexSummary::default()
    };
    let (extract_options, pattern_errors) = db.extract_options()?;
    for e in &pattern_errors {
        tracing::warn!(
            name: "pattern.invalid",
            { pattern.text = e.pattern, pattern.reason = e.reason },
            "pattern of the settings is left out"
        );
    }

    let settings = db.scan_settings()?;
    let pool = scan_pool(settings.threads)?;
    let pool = pool.as_ref();
    let candidates = install(pool, || scan::discover(adapters, roots, &settings.discover));
    let discovered: HashSet<String> = candidates
        .iter()
        .map(|f| f.path.display().to_string())
        .collect();
    summary.found = candidates.len();
    let stamps = if options.force {
        HashMap::new()
    } else {
        db.stamps()?
    };
    let (unchanged, to_extract): (Vec<Found>, Vec<Found>) = candidates
        .into_iter()
        .partition(|found| is_unchanged(found, &stamps));
    summary.unchanged = unchanged.len();
    on_event(IndexEvent::Discovered {
        total: to_extract.len(),
        unchanged: summary.unchanged,
    });

    let mut progress = ScanProgress {
        total: to_extract.len(),
        ..ScanProgress::default()
    };
    let extraction = Extraction {
        projects: &to_extract,
        options: &extract_options,
        pool,
        cancel,
    };
    let written = extraction.run(db, &mut progress, &mut on_event);

    summary.added = progress.added;
    summary.updated = progress.updated;
    summary.errors = progress.errors;
    summary.cancelled = cancel.load(Ordering::Relaxed);
    if written.is_ok() && !summary.cancelled && settings.prune_missing {
        summary.removed = prune(db, roots, &discovered)?;
    }
    summary.message = summary.outcome(&written);
    summary.elapsed = started.elapsed();
    db.finish_scan(&ScanRecord {
        id: summary.scan_id,
        found: summary.found,
        added: summary.added,
        updated: summary.updated,
        errors: summary.errors,
        message: summary.message.clone(),
        ..ScanRecord::default()
    })?;

    progress.finished = true;
    progress.message.clone_from(&summary.message);
    on_event(IndexEvent::Progress(progress));
    written.map(|()| summary)
}

/// The threads that read projects: `threads` of them, or `None` for one per
/// processor. A bounded pool keeps network shares from being flooded with
/// requests.
fn scan_pool(threads: usize) -> Result<Option<rayon::ThreadPool>> {
    if threads == 0 {
        return Ok(None);
    }
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .thread_name(|i| format!("scan-{i}"))
        .build()?;
    Ok(Some(pool))
}

/// Whether the index has the project as it is now, read by the same rules.
fn is_unchanged(Found { path, adapter }: &Found, stamps: &HashMap<String, Stamp>) -> bool {
    let Some(stored) = stamps.get(&path.display().to_string()) else {
        return false;
    };
    let Some((size, modified)) = file_stamp(path) else {
        return false;
    };
    stored.system == adapter.id()
        && stored.extractor_version == Some(i64::from(adapter.extractor_version()))
        && stored.file_size == i64::try_from(size).unwrap_or(-1)
        && stored.modified_date == modified
}

impl IndexSummary {
    /// The scan in a sentence, for the history and the status bar.
    fn outcome(&self, written: &Result<()>) -> String {
        match written {
            Err(e) => format!("Scan failed: {e}"),
            Ok(()) if self.cancelled => "Cancelled by user".to_string(),
            Ok(()) if self.found == 0 => "No projects found".to_string(),
            Ok(()) => {
                let mut message = format!(
                    "Scan complete: {} found, {} added, {} updated, {} unchanged, {} with errors",
                    self.found, self.added, self.updated, self.unchanged, self.errors
                );
                if self.removed > 0 {
                    let _ = write!(message, ", {} removed", self.removed);
                }
                message
            }
        }
    }
}

/// Reading the projects that are new or changed.
struct Extraction<'a> {
    projects: &'a [Found],
    options: &'a ExtractOptions,
    pool: Option<&'a rayon::ThreadPool>,
    cancel: &'a AtomicBool,
}

impl Extraction<'_> {
    /// Extract on the pool, and write what comes in batches on this thread.
    fn run(
        &self,
        db: &mut Database,
        progress: &mut ScanProgress,
        on_event: &mut impl FnMut(IndexEvent),
    ) -> Result<()> {
        let stop = AtomicBool::new(false);
        let stopped = || self.cancel.load(Ordering::Relaxed) || stop.load(Ordering::Relaxed);
        std::thread::scope(|s| {
            let (tx, rx) = mpsc::channel::<CamProject>();
            s.spawn(|| {
                install(self.pool, || {
                    self.projects.par_iter().for_each_with(tx, |tx, found| {
                        if !stopped() {
                            // A closed channel means the writer gave up; stop quietly.
                            let _ = tx.send(extract_as(found.adapter, &found.path, self.options));
                        }
                    });
                });
            });

            let mut batch: Vec<CamProject> = Vec::with_capacity(BATCH_SIZE);
            let mut last_event: Option<Instant> = None;
            for project in rx {
                progress.processed += 1;
                if project.error.is_some() {
                    progress.errors += 1;
                }
                progress.current.clone_from(&project.source_path);
                batch.push(project);
                if batch.len() >= BATCH_SIZE
                    && let Err(e) = write_batch(db, &mut batch, progress)
                {
                    stop.store(true, Ordering::Relaxed);
                    return Err(e);
                }
                if last_event.is_none_or(|at| at.elapsed() >= PROGRESS_INTERVAL) {
                    on_event(IndexEvent::Progress(progress.clone()));
                    last_event = Some(Instant::now());
                }
            }
            write_batch(db, &mut batch, progress)
        })
    }
}

/// Write the projects of `batch`, count them, and empty it.
fn write_batch(
    db: &mut Database,
    batch: &mut Vec<CamProject>,
    progress: &mut ScanProgress,
) -> Result<()> {
    for outcome in db.upsert_projects(batch)? {
        match outcome {
            UpsertOutcome::Inserted(_) => progress.added += 1,
            UpsertOutcome::Updated(_) => progress.updated += 1,
        }
    }
    batch.clear();
    Ok(())
}

/// Remove indexed projects under `roots` that this scan did not find (deleted,
/// moved, or now excluded). Roots that are not reachable are skipped, so an
/// offline network drive never empties the index.
fn prune(db: &mut Database, roots: &[PathBuf], discovered: &HashSet<String>) -> Result<usize> {
    let reachable: Vec<PathBuf> = roots
        .iter()
        .filter(|r| r.is_dir())
        .map(|r| dunce::canonicalize(r).unwrap_or_else(|_| r.clone()))
        .collect();
    if reachable.is_empty() {
        return Ok(0);
    }
    let gone: Vec<String> = db
        .stamps()?
        .into_keys()
        .filter(|path| !discovered.contains(path))
        .filter(|path| {
            reachable
                .iter()
                .any(|root| Path::new(path).starts_with(root))
        })
        .collect();
    if !gone.is_empty() {
        tracing::info!(
            name: "index.pruned",
            { projects.count = gone.len() },
            "projects that are gone or excluded leave the index"
        );
    }
    db.delete_projects(&gone)
}
