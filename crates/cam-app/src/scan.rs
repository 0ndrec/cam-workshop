//! Background scanning: the indexing pipeline runs on its own thread with its
//! own database connection and reports to the UI through a channel.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use cam_adapters::ADAPTERS;
use cam_core::model::ScanProgress;
use cam_db::Database;
use cam_db::index::{self, IndexEvent, IndexOptions, IndexSummary};
use futures::channel::mpsc::{UnboundedReceiver, unbounded};

pub enum ScanMessage {
    Event(IndexEvent),
    Done(Result<IndexSummary, String>),
}

/// A running scan, as the UI sees it.
pub struct RunningScan {
    pub cancel: Arc<AtomicBool>,
    pub progress: ScanProgress,
}

/// Start scanning `roots` into the database at `db_path`. Messages end with
/// exactly one [`ScanMessage::Done`], after which the channel closes.
pub fn spawn(
    db_path: PathBuf,
    roots: Vec<PathBuf>,
    force: bool,
) -> (Arc<AtomicBool>, UnboundedReceiver<ScanMessage>) {
    let cancel = Arc::new(AtomicBool::new(false));
    let (tx, rx) = unbounded();
    let flag = Arc::clone(&cancel);
    std::thread::Builder::new()
        .name("scanner".into())
        .spawn(move || {
            let result = Database::open(&db_path)
                .and_then(|mut db| {
                    index::run(
                        &mut db,
                        ADAPTERS,
                        &roots,
                        &IndexOptions { force },
                        &flag,
                        |event| {
                            let _ = tx.unbounded_send(ScanMessage::Event(event));
                        },
                    )
                })
                .map_err(|e| e.to_string());
            let _ = tx.unbounded_send(ScanMessage::Done(result));
        })
        .expect("failed to start the scanner thread");
    (cancel, rx)
}
