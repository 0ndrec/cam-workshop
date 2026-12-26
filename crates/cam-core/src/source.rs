//! Uniform read access to a project stored as a ZIP archive (such as a `.prz`) or
//! a folder, for the systems whose projects are either.

use std::fs::File;
use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use walkdir::WalkDir;
use zip::ZipArchive;

use crate::extract::ExtractError;

/// Upper bound for a single read buffer pre-allocation (guards against bogus sizes).
const MAX_PREALLOC: u64 = 64 * 1024 * 1024;

/// One file of a project.
#[derive(Debug, Clone)]
pub struct Entry {
    /// Path inside the project, `/`-separated.
    pub path: String,
    /// Size in bytes, not compressed.
    pub size: u64,
    /// When it was changed, when the storage tells; archives do not.
    pub modified: Option<SystemTime>,
    /// Index in the archive (unused for folders).
    index: usize,
}

/// The files of a project, in an archive or in a folder.
#[derive(Debug)]
pub struct Source(Storage);

#[derive(Debug)]
enum Storage {
    Zip(Box<ZipArchive<BufReader<File>>>),
    Dir(PathBuf),
}

impl Source {
    /// Open a project and list its files in storage order (archive order, or
    /// file-name order for folders). Lists metadata only; nothing is decompressed.
    ///
    /// # Errors
    ///
    /// If the file or folder cannot be read, or the archive is damaged.
    pub fn open(
        path: impl AsRef<Path>,
        compressed: bool,
    ) -> Result<(Self, Vec<Entry>), ExtractError> {
        let path = path.as_ref();
        if compressed {
            let file = BufReader::with_capacity(64 * 1024, File::open(path)?);
            let mut archive = ZipArchive::new(file)?;
            let mut entries = Vec::with_capacity(archive.len());
            for index in 0..archive.len() {
                let file = archive.by_index_raw(index)?;
                if file.is_dir() {
                    continue;
                }
                match file.name() {
                    Ok(name) => entries.push(Entry {
                        path: name.replace('\\', "/"),
                        size: file.size(),
                        modified: None,
                        index,
                    }),
                    Err(e) => tracing::warn!(
                        name: "archive.entry.skipped",
                        { archive.path = %path.display(), entry.index = index, error = %e },
                        "archive entry has no readable name"
                    ),
                }
            }
            Ok((Source(Storage::Zip(Box::new(archive))), entries))
        } else {
            let mut entries = Vec::new();
            for item in WalkDir::new(path).sort_by_file_name() {
                let item = match item {
                    Ok(item) if item.file_type().is_file() => item,
                    Ok(_) => continue,
                    Err(e) => {
                        tracing::debug!(
                            name: "folder.entry.skipped",
                            { folder.path = %path.display(), error = %e },
                            "folder entry could not be read"
                        );
                        continue;
                    }
                };
                let Ok(rel) = item.path().strip_prefix(path) else {
                    continue;
                };
                let meta = item.metadata().ok();
                entries.push(Entry {
                    path: rel.to_string_lossy().replace('\\', "/"),
                    size: meta.as_ref().map_or(0, std::fs::Metadata::len),
                    modified: meta.and_then(|m| m.modified().ok()),
                    index: 0,
                });
            }
            Ok((Source(Storage::Dir(path.to_path_buf())), entries))
        }
    }

    /// Read a whole file.
    ///
    /// # Errors
    ///
    /// If the file cannot be read or unpacked.
    pub fn read(&mut self, entry: &Entry) -> io::Result<Vec<u8>> {
        match &mut self.0 {
            Storage::Zip(archive) => {
                let mut file = archive.by_index(entry.index).map_err(io::Error::other)?;
                let mut buf = Vec::with_capacity(entry.size.min(MAX_PREALLOC) as usize);
                file.read_to_end(&mut buf)?;
                Ok(buf)
            }
            Storage::Dir(root) => std::fs::read(root.join(&entry.path)),
        }
    }
}

/// Read the file `rel` of the project at `path`, a folder or a ZIP archive.
///
/// # Errors
///
/// If the project cannot be read or has no file `rel`.
pub fn read_file(path: impl AsRef<Path>, rel: &str) -> Result<Vec<u8>, ExtractError> {
    let path = path.as_ref();
    if path.is_dir() {
        return Ok(std::fs::read(path.join(rel))?);
    }
    let (mut source, entries) = Source::open(path, true)?;
    let entry = entries.iter().find(|e| e.path == rel).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            format!("{rel} is not in the project"),
        )
    })?;
    Ok(source.read(entry)?)
}
