//! Application settings and scan history.
//!
//! Keys and value formats are those of the Python version, so existing
//! settings carry over.

use std::collections::HashMap;

use cam_core::extract::{Aliases, ExtractOptions, FieldPatterns};
use cam_core::patterns::{PatternError, PatternSet};
use cam_core::scan::DiscoverOptions;
use rusqlite::OptionalExtension;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::db::Database;
use crate::error::Result;
use crate::projects::now_iso;

/// Setting keys.
pub mod keys {
    /// JSON list of root folder paths.
    pub const ROOT_FOLDERS: &str = "root_folders";
    /// `system`, `dark` or `light`.
    pub const THEME_MODE: &str = "theme_mode";
    /// JSON list of customer-name pattern lines.
    pub const CUSTOMER_PATTERNS: &str = "customer_path_patterns";
    /// JSON object: field name -> list of pattern lines.
    pub const FIELD_PATTERNS: &str = "field_extraction_patterns";
    /// JSON of how project files are read (`cam_core::extract::ReadOptions`).
    pub const READING: &str = "reading";
    /// Whether the Python version used the running SolidCAM.
    pub const SOLIDCAM_ENABLED: &str = "solidcam_enabled";
    /// Name the automation of SolidCAM is registered under.
    pub const SOLIDCAM_PROG_ID: &str = "solidcam_prog_id";
    /// Whether the Python version opened projects through the running SolidCAM.
    pub const SOLIDCAM_USE_API_FOR_OPEN: &str = "solidcam_use_api_for_open";

    // Added by the Rust version.
    /// JSON list of folder/file name wildcards that scans skip.
    pub const SCAN_EXCLUDE: &str = "scan_exclude";
    /// Folder levels below a root that scans search; `0` or missing: no limit.
    pub const SCAN_MAX_DEPTH: &str = "scan_max_depth";
    /// Whether scans find `.prz` archives (default yes).
    pub const SCAN_ARCHIVES: &str = "scan_archives";
    /// Whether scans find project folders (default yes).
    pub const SCAN_FOLDERS: &str = "scan_folders";
    /// JSON list of the extensions of other files that are a project each.
    pub const SCAN_FILES: &str = "scan_files";
    /// Reader threads; `0` or missing: one per CPU core.
    pub const SCAN_THREADS: &str = "scan_threads";
    /// Re-scan the saved folders when the application starts (default no).
    pub const SCAN_ON_STARTUP: &str = "scan_on_startup";
    /// Remove projects that are gone or excluded after a scan (default no).
    pub const SCAN_PRUNE: &str = "scan_prune_missing";
    /// Re-scan a root folder when files change in it (default no).
    pub const SCAN_WATCH: &str = "scan_watch";
    /// Show which indexed project is open in its CAM system (default yes).
    pub const SHOW_OPEN_PROJECT: &str = "show_open_project";
    /// JSON list of `[name as extracted, name to show]` machine pairs.
    pub const MACHINE_ALIASES: &str = "machine_aliases";
    /// JSON list of `[name as extracted, name to show]` customer pairs.
    pub const CUSTOMER_ALIASES: &str = "customer_aliases";
    /// `system`, `solidcam` (the CAM system itself, whichever it is) or
    /// `program` (missing: from the SolidCAM keys).
    pub const OPEN_WITH: &str = "open_with";
    /// Program that opens projects when `open_with` is `program`.
    pub const OPEN_PROGRAM: &str = "open_program";
    /// Its arguments; `{path}` stands for the project.
    pub const OPEN_ARGUMENTS: &str = "open_arguments";
    /// `iso`, `dmy` or `mdy`.
    pub const DATE_FORMAT: &str = "date_format";
    /// JSON list of result-table column keys that are hidden.
    pub const HIDDEN_COLUMNS: &str = "hidden_columns";
    /// JSON lists of column keys in the order the user dragged them to: the
    /// results, the tools and the operations tables.
    pub const RESULT_COLUMN_ORDER: &str = "result_column_order";
    /// The same of the table of tools.
    pub const TOOL_COLUMN_ORDER: &str = "tool_column_order";
    /// The same of the table of operations.
    pub const OPERATION_COLUMN_ORDER: &str = "operation_column_order";
    /// JSON of the tool sheet settings (`cam_sheet::SheetOptions`).
    pub const TOOL_SHEET: &str = "tool_sheet";
    /// JSON of what the plan offers to choose from
    /// ([`PlanOptions`](crate::plan::PlanOptions)).
    pub const PLAN: &str = "plan";

    /// How to reach the running system of the adapter `id`
    /// (`cam_core::adapter::LiveCam`).
    #[must_use]
    pub fn connection(id: &str) -> String {
        match id {
            // The Python version's key.
            "solidcam" => SOLIDCAM_PROG_ID.to_string(),
            _ => format!("connection_{id}"),
        }
    }
}

/// How scans search the root folders, from the settings.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ScanSettings {
    /// What is a project, and what is skipped.
    pub discover: DiscoverOptions,
    /// Reader threads; `0` for one per CPU core.
    pub threads: usize,
    /// Remove projects under the scanned roots that were not found again.
    pub prune_missing: bool,
    /// Re-scan the saved folders at startup.
    pub on_startup: bool,
    /// Re-scan a root folder when files change in it.
    pub watch: bool,
}

/// One row of the scan history.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanRecord {
    /// Its number.
    pub id: i64,
    /// The folders searched.
    pub root_path: String,
    /// When it started, ISO 8601.
    pub started_at: String,
    /// When it ended; `None` when it did not.
    pub finished_at: Option<String>,
    /// Projects found.
    pub found: usize,
    /// Projects that were new in the index.
    pub added: usize,
    /// Projects that replaced what the index had.
    pub updated: usize,
    /// Projects that could not be read whole.
    pub errors: usize,
    /// The same in a sentence.
    pub message: String,
}

impl Database {
    /// The value stored under `key`.
    ///
    /// # Errors
    ///
    /// If the database cannot be read.
    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT value FROM app_settings WHERE key = ?1",
                [key],
                |r| r.get(0),
            )
            .optional()?
            .flatten())
    }

    /// Store `value` under `key`.
    ///
    /// # Errors
    ///
    /// If the database cannot be written.
    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO app_settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [key, value],
        )?;
        Ok(())
    }

    /// A JSON setting; `None` when missing or not valid for `T`.
    ///
    /// # Errors
    ///
    /// If the database cannot be read.
    pub fn setting_json<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        Ok(self.setting(key)?.and_then(|raw| {
            serde_json::from_str(&raw)
                .inspect_err(|e| {
                    tracing::warn!(
                        name: "setting.invalid",
                        { setting.key = key, error = %e },
                        "stored setting is not valid; its default is used"
                    );
                })
                .ok()
        }))
    }

    /// Store `value` under `key` as JSON.
    ///
    /// # Errors
    ///
    /// If `value` has no JSON form, or the database cannot be written.
    pub fn set_setting_json<T: Serialize + ?Sized>(&self, key: &str, value: &T) -> Result<()> {
        self.set_setting(key, &serde_json::to_string(value)?)
    }

    /// `"1"`, `"true"`, `"yes"` (any case) are true; `None` when missing.
    ///
    /// # Errors
    ///
    /// If the database cannot be read.
    pub fn setting_bool(&self, key: &str) -> Result<Option<bool>> {
        Ok(self
            .setting(key)?
            .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes")))
    }

    /// Store a switch under `key`.
    ///
    /// # Errors
    ///
    /// If the database cannot be written.
    pub fn set_setting_bool(&self, key: &str, value: bool) -> Result<()> {
        self.set_setting(key, if value { "1" } else { "0" })
    }

    /// The folders to scan.
    ///
    /// # Errors
    ///
    /// If the database cannot be read.
    pub fn root_folders(&self) -> Result<Vec<String>> {
        Ok(self.setting_json(keys::ROOT_FOLDERS)?.unwrap_or_default())
    }

    /// Store the folders to scan.
    ///
    /// # Errors
    ///
    /// If the database cannot be written.
    pub fn set_root_folders(&self, folders: &[String]) -> Result<()> {
        self.set_setting_json(keys::ROOT_FOLDERS, folders)
    }

    /// Extraction options from the stored customer and field patterns, plus
    /// the pattern lines that could not be parsed.
    ///
    /// # Errors
    ///
    /// If the database cannot be read.
    pub fn extract_options(&self) -> Result<(ExtractOptions, Vec<PatternError>)> {
        let mut errors = Vec::new();
        let mut parse = |lines: &[String]| {
            let (set, mut e) = PatternSet::parse(lines);
            errors.append(&mut e);
            set
        };
        let customer: Vec<String> = self
            .setting_json(keys::CUSTOMER_PATTERNS)?
            .unwrap_or_default();
        let fields: HashMap<String, Vec<String>> =
            self.setting_json(keys::FIELD_PATTERNS)?.unwrap_or_default();
        let field = |name: &str| fields.get(name).cloned().unwrap_or_default();
        let options = ExtractOptions {
            read: self.setting_json(keys::READING)?.unwrap_or_default(),
            customer: parse(&customer),
            fields: FieldPatterns {
                machine: parse(&field("machine")),
                post_processor: parse(&field("post_processor")),
                material: parse(&field("material")),
                raw_stock_type: parse(&field("raw_stock_type")),
            },
            machine_aliases: Aliases::new(self.aliases(keys::MACHINE_ALIASES)?),
            customer_aliases: Aliases::new(self.aliases(keys::CUSTOMER_ALIASES)?),
        };
        Ok((options, errors))
    }

    fn setting_usize(&self, key: &str) -> Result<Option<usize>> {
        Ok(self.setting(key)?.and_then(|v| v.trim().parse().ok()))
    }

    /// How to scan, with the defaults for what is not stored.
    ///
    /// # Errors
    ///
    /// If the database cannot be read.
    pub fn scan_settings(&self) -> Result<ScanSettings> {
        Ok(ScanSettings {
            discover: DiscoverOptions {
                exclude: self.setting_json(keys::SCAN_EXCLUDE)?.unwrap_or_default(),
                max_depth: self.setting_usize(keys::SCAN_MAX_DEPTH)?.filter(|d| *d > 0),
                archives: self.setting_bool(keys::SCAN_ARCHIVES)?.unwrap_or(true),
                folders: self.setting_bool(keys::SCAN_FOLDERS)?.unwrap_or(true),
                files: self.setting_json(keys::SCAN_FILES)?.unwrap_or_default(),
            },
            threads: self.setting_usize(keys::SCAN_THREADS)?.unwrap_or(0),
            prune_missing: self.setting_bool(keys::SCAN_PRUNE)?.unwrap_or(false),
            on_startup: self.setting_bool(keys::SCAN_ON_STARTUP)?.unwrap_or(false),
            watch: self.setting_bool(keys::SCAN_WATCH)?.unwrap_or(false),
        })
    }

    /// Store how to scan.
    ///
    /// # Errors
    ///
    /// If the database cannot be written.
    pub fn set_scan_settings(&self, scan: &ScanSettings) -> Result<()> {
        self.set_setting_json(keys::SCAN_EXCLUDE, &scan.discover.exclude)?;
        self.set_setting(
            keys::SCAN_MAX_DEPTH,
            &scan.discover.max_depth.unwrap_or(0).to_string(),
        )?;
        self.set_setting_bool(keys::SCAN_ARCHIVES, scan.discover.archives)?;
        self.set_setting_bool(keys::SCAN_FOLDERS, scan.discover.folders)?;
        self.set_setting_json(keys::SCAN_FILES, &scan.discover.files)?;
        self.set_setting(keys::SCAN_THREADS, &scan.threads.to_string())?;
        self.set_setting_bool(keys::SCAN_PRUNE, scan.prune_missing)?;
        self.set_setting_bool(keys::SCAN_ON_STARTUP, scan.on_startup)?;
        self.set_setting_bool(keys::SCAN_WATCH, scan.watch)
    }

    /// `(name as extracted, name to show)` pairs stored under `key`.
    ///
    /// # Errors
    ///
    /// If the database cannot be read.
    pub fn aliases(&self, key: &str) -> Result<Vec<(String, String)>> {
        Ok(self.setting_json(key)?.unwrap_or_default())
    }

    /// Store renames under `key`.
    ///
    /// # Errors
    ///
    /// If the database cannot be written.
    pub fn set_aliases(&self, key: &str, pairs: &[(String, String)]) -> Result<()> {
        self.set_setting_json(key, pairs)
    }

    /// Record the start of a scan; returns its id.
    ///
    /// # Errors
    ///
    /// If the database cannot be written.
    pub fn start_scan(&self, root_path: &str) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO scan_history (root_path, started_at) VALUES (?1, ?2)",
            [root_path, &now_iso()],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Record the end and the outcome of the scan `record.id`.
    ///
    /// # Errors
    ///
    /// If the database cannot be written.
    pub fn finish_scan(&self, record: &ScanRecord) -> Result<()> {
        self.conn.execute(
            "UPDATE scan_history SET finished_at = ?1, projects_found = ?2, projects_added = ?3,
                 projects_updated = ?4, errors = ?5, message = ?6
             WHERE id = ?7",
            rusqlite::params![
                now_iso(),
                record.found,
                record.added,
                record.updated,
                record.errors,
                record.message,
                record.id,
            ],
        )?;
        Ok(())
    }

    /// Most recent scans first.
    ///
    /// # Errors
    ///
    /// If the database cannot be read.
    pub fn recent_scans(&self, limit: u32) -> Result<Vec<ScanRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, root_path, started_at, finished_at, projects_found, projects_added,
                    projects_updated, errors, message
             FROM scan_history ORDER BY started_at DESC, id DESC LIMIT ?1",
        )?;
        let scans = stmt
            .query_map([limit], |r| {
                Ok(ScanRecord {
                    id: r.get(0)?,
                    root_path: r.get(1)?,
                    started_at: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                    finished_at: r.get(3)?,
                    found: r.get::<_, Option<usize>>(4)?.unwrap_or(0),
                    added: r.get::<_, Option<usize>>(5)?.unwrap_or(0),
                    updated: r.get::<_, Option<usize>>(6)?.unwrap_or(0),
                    errors: r.get::<_, Option<usize>>(7)?.unwrap_or(0),
                    message: r.get::<_, Option<String>>(8)?.unwrap_or_default(),
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(scans)
    }
}
