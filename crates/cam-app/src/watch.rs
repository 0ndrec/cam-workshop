//! Watching the root folders: a change in one (a project saved, copied,
//! renamed or deleted) scans that folder again once it has been quiet for a
//! moment.
//!
//! Windows reports writes, new, deleted and renamed files and attribute
//! changes; reading a file reports nothing, so the scans the changes start
//! cause no changes of their own.

use std::path::{Path, PathBuf};
use std::time::Duration;

use futures::channel::mpsc::{UnboundedReceiver, unbounded};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};

/// How long a root folder stays quiet before it is scanned again.
pub const QUIET: Duration = Duration::from_secs(4);

/// Watches root folders while it lives.
pub struct RootWatcher {
    pub roots: Vec<PathBuf>,
    _watcher: RecommendedWatcher,
}

/// Watch `roots`; the receiver gets the root folder of every change. Also
/// returns the folders that cannot be watched, with the reason.
pub fn watch(
    roots: &[PathBuf],
    ignore: Vec<PathBuf>,
) -> Result<(RootWatcher, UnboundedReceiver<PathBuf>, Vec<String>), String> {
    let (sender, receiver) = unbounded();
    let owned = roots.to_vec();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        let Ok(event) = event else {
            return;
        };
        if !matters(event.kind) {
            return;
        }
        for path in &event.paths {
            if ignored(path, &ignore) {
                continue;
            }
            if let Some(root) = owned.iter().find(|root| path.starts_with(root)) {
                let _ = sender.unbounded_send(root.clone());
            }
        }
    })
    .map_err(|e| e.to_string())?;
    let mut failed = Vec::new();
    let mut reached = Vec::new();
    for root in roots {
        match watcher.watch(root, RecursiveMode::Recursive) {
            Ok(()) => reached.push(root.clone()),
            Err(e) => failed.push(format!("{}: {e}", root.display())),
        }
    }
    Ok((
        RootWatcher {
            roots: reached,
            _watcher: watcher,
        },
        receiver,
        failed,
    ))
}

fn matters(kind: EventKind) -> bool {
    matches!(
        kind,
        EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_) | EventKind::Any
    )
}

/// Files whose changes say nothing about projects: lock and temporary files
/// (SolidWorks writes `~$name.SLDASM` while a document is open), and the
/// index itself should it sit in a root folder.
pub fn ignored(path: &Path, ignore: &[PathBuf]) -> bool {
    let name = path
        .file_name()
        .map_or_default(|n| n.to_string_lossy().to_ascii_lowercase());
    name.starts_with("~$")
        || [".tmp", ".lck"].iter().any(|end| name.ends_with(end))
        || ignore.iter().any(|prefix| {
            path.to_string_lossy()
                .to_ascii_lowercase()
                .starts_with(&prefix.to_string_lossy().to_ascii_lowercase())
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignored_files() {
        let index = vec![PathBuf::from(r"D:\Jobs\projects.db")];
        let no = |p: &str| !ignored(Path::new(p), &index);
        assert!(no(r"D:\Jobs\ACME\10018.prz"));
        assert!(no(r"D:\Jobs\S1000\S1000\JA00001.dat.xml"));
        assert!(!no(r"D:\Jobs\S1000\S1000\~$S1000.SLDASM"));
        assert!(!no(r"D:\Jobs\S1000\S1000\swx1234.TMP"));
        assert!(!no(r"D:\Jobs\projects.db-wal"), "the index");
    }

    /// A file written in a watched folder reports that folder.
    #[test]
    fn changes_report_their_root() {
        use futures::StreamExt;
        let dir = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(dir.path()).unwrap();
        let (_watcher, mut changes, failed) =
            watch(std::slice::from_ref(&root), Vec::new()).unwrap();
        assert_eq!(failed, [""; 0]);
        std::fs::create_dir(root.join("P1")).unwrap();
        std::fs::write(root.join("P1").join("P1.prz"), b"PK").unwrap();
        let reported = futures::executor::block_on(async {
            futures::future::select(
                Box::pin(changes.next()),
                Box::pin(async {
                    std::thread::sleep(Duration::from_secs(5));
                }),
            )
            .await
        });
        match reported {
            futures::future::Either::Left((Some(reported), _)) => assert_eq!(reported, root),
            _ => panic!("no change reported"),
        }
    }
}
