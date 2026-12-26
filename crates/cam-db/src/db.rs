//! Opening the database, connection settings, maintenance and aggregate queries.

use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::Connection;
use serde::Serialize;

use crate::error::Result;
use crate::schema;

/// The index database. One instance per thread; open a second one on the same
/// file for concurrent reading (WAL allows readers alongside the writer).
#[derive(Debug)]
pub struct Database {
    pub(crate) conn: Connection,
    path: Option<PathBuf>,
}

/// Counters shown in the status bar.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Statistics {
    /// Projects in the index.
    pub total_projects: usize,
    /// Projects that are one file.
    pub compressed_projects: usize,
    /// Operations of all projects.
    pub total_operations: usize,
    /// 5-axis projects.
    pub five_axis_projects: usize,
}

/// Distinct values for filter drop-downs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct FilterOptions {
    /// `CamAdapter::id` of the CAM systems with projects.
    pub systems: Vec<String>,
    /// Names and versions of the CAM systems.
    pub versions: Vec<String>,
    /// Machines.
    pub machines: Vec<String>,
    /// Post-processors.
    pub post_processors: Vec<String>,
    /// Materials.
    pub materials: Vec<String>,
    /// Types of stock.
    pub stock_types: Vec<String>,
    /// Customers.
    pub customers: Vec<String>,
}

impl Database {
    /// Open (or create) the database at `path` and bring its schema up to date.
    ///
    /// A database written by the Python version (schema v2) is first copied
    /// to `<path>.bak-v2` with `VACUUM INTO`, which is consistent even in WAL mode.
    ///
    /// # Errors
    ///
    /// If the file or its folder cannot be created or read, or the schema cannot be brought up to
    /// date (a newer version of CAM-workshop wrote it).
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir)?;
        }
        let mut conn = Connection::open(path)?;
        configure(&conn)?;
        let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version == 2 {
            let backup = PathBuf::from(format!("{}.bak-v2", path.display()));
            if !backup.exists() {
                tracing::info!(
                    name: "database.backup.started",
                    { backup.path = %backup.display() },
                    "database of the Python version is copied before its migration"
                );
                conn.execute("VACUUM INTO ?1", [backup.to_string_lossy()])?;
            }
        }
        schema::migrations().to_latest(&mut conn)?;
        Ok(Database {
            conn,
            path: Some(path.to_path_buf()),
        })
    }

    /// A private in-memory database (tests, previews).
    ///
    /// # Errors
    ///
    /// If SQLite cannot make a database.
    pub fn open_in_memory() -> Result<Self> {
        let mut conn = Connection::open_in_memory()?;
        configure(&conn)?;
        schema::migrations().to_latest(&mut conn)?;
        Ok(Database { conn, path: None })
    }

    /// `data/projects.db` next to the executable if it exists (portable
    /// install), otherwise `%LOCALAPPDATA%\CAM-Workshop\projects.db`.
    #[must_use]
    pub fn default_path() -> PathBuf {
        let portable = std::env::current_exe()
            .ok()
            .and_then(|exe| Some(exe.parent()?.join("data").join("projects.db")));
        if let Some(path) = portable.filter(|p| p.is_file()) {
            return path;
        }
        dirs::data_local_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("CAM-Workshop")
            .join("projects.db")
    }

    /// The file of the database; `None` in memory.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// The version of the schema the database is at ([`SCHEMA_VERSION`](crate::SCHEMA_VERSION)).
    ///
    /// # Errors
    ///
    /// If the database cannot be read.
    pub fn schema_version(&self) -> Result<i64> {
        Ok(self
            .conn
            .pragma_query_value(None, "user_version", |r| r.get(0))?)
    }

    /// Count what is indexed.
    ///
    /// # Errors
    ///
    /// If the database cannot be read.
    pub fn statistics(&self) -> Result<Statistics> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*),
                    COALESCE(SUM(is_compressed = 1), 0),
                    COALESCE(SUM(total_operations), 0),
                    COALESCE(SUM(has_5axis = 1), 0)
             FROM projects",
            [],
            |r| {
                Ok(Statistics {
                    total_projects: r.get(0)?,
                    compressed_projects: r.get(1)?,
                    total_operations: r.get(2)?,
                    five_axis_projects: r.get(3)?,
                })
            },
        )?)
    }

    /// The values the indexed projects have, for the filters.
    ///
    /// # Errors
    ///
    /// If the database cannot be read.
    pub fn filter_options(&self) -> Result<FilterOptions> {
        let distinct = |column: &str| -> Result<Vec<String>> {
            let sql = format!(
                "SELECT DISTINCT {column} FROM projects WHERE {column} IS NOT NULL AND {column} != '' ORDER BY {column}"
            );
            let mut stmt = self.conn.prepare(&sql)?;
            let values = stmt
                .query_map([], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            Ok(values)
        };
        Ok(FilterOptions {
            systems: distinct("system")?,
            versions: distinct("scam_version")?,
            machines: distinct("machine")?,
            post_processors: distinct("post_processor")?,
            materials: distinct("material")?,
            stock_types: distinct("raw_stock_type")?,
            customers: distinct("customer")?,
        })
    }

    /// Remove all projects and the scan history; the settings and the plan stay.
    ///
    /// # Errors
    ///
    /// If the database cannot be written.
    pub fn clear_index(&mut self) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute_batch(
            "DELETE FROM operations;
             DELETE FROM tools;
             DELETE FROM projects;
             DELETE FROM scan_history;
             INSERT INTO projects_fts(projects_fts) VALUES('rebuild');",
        )?;
        tx.commit()?;
        Ok(())
    }
}

fn configure(conn: &Connection) -> Result<()> {
    conn.pragma_update(None, "foreign_keys", true)?;
    conn.pragma_update_and_check(None, "journal_mode", "WAL", |r| r.get::<_, String>(0))?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "temp_store", "MEMORY")?;
    conn.busy_timeout(Duration::from_secs(5))?;
    Ok(())
}
