//! Schema and migrations, tracked by `PRAGMA user_version` (as the Python version did).
//!
//! | Version | Change |
//! |---|---|
//! | 1 | Base schema: projects, operations, tools, scan history, presets, settings, FTS5 index |
//! | 2 | `projects.customer` (+ FTS rebuild) — only applied to very old databases |
//! | 3 | Tool details, rotary axes, extractor version; indexes on child tables |
//! | 4 | Part file and program data: model path, units, stock/part sizes; operation setup, type, tool, depth, speed; tool lengths and use |
//! | 5 | `projects.system`: the CAM system each project is of |
//! | 6 | `projects.setups`: the setups by name |
//! | 7 | The plan: `machines`, `machine_setups`, `jobs` |
//! | 8 | `machines.endpoints`: network addresses and types of connection |
//!
//! Versions 1–2 are the exact DDL of the Python version, so databases move
//! between the two without conversion; later versions only add tables, columns and
//! indexes.

use rusqlite::Transaction;
use rusqlite_migration::{HookResult, M, Migrations};

/// The version of the schema this build reads and writes.
pub const SCHEMA_VERSION: i64 = 8;

const V1_BASE: &str = "
CREATE TABLE IF NOT EXISTS projects (
    id INTEGER PRIMARY KEY,
    file_path TEXT UNIQUE NOT NULL,
    file_name TEXT,
    file_size INTEGER,
    modified_date TEXT,
    project_name TEXT,
    customer TEXT,
    scam_version TEXT,
    machine TEXT,
    post_processor TEXT,
    material TEXT,
    raw_stock_type TEXT,
    total_operations INTEGER,
    has_5axis BOOLEAN DEFAULT 0,
    is_compressed BOOLEAN DEFAULT 0,
    source_path TEXT,
    cad_files TEXT,
    solidworks_files TEXT,
    ja_folders TEXT,
    version_info TEXT,
    checkpoint_data TEXT,
    gem_tooltip_info TEXT,
    m_tab_data TEXT,
    target_stl TEXT,
    error TEXT,
    created_at TEXT DEFAULT CURRENT_TIMESTAMP,
    updated_at TEXT DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS operations (
    id INTEGER PRIMARY KEY,
    project_id INTEGER NOT NULL,
    job_name TEXT,
    time_total TEXT,
    length_total REAL,
    time_xy TEXT,
    length_xy REAL,
    bbox_min TEXT,
    bbox_max TEXT,
    FOREIGN KEY (project_id) REFERENCES projects(id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS tools (
    id INTEGER PRIMARY KEY,
    project_id INTEGER NOT NULL,
    tool_number INTEGER,
    diameter REAL,
    name TEXT,
    file_name TEXT,
    FOREIGN KEY (project_id) REFERENCES projects(id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS scan_history (
    id INTEGER PRIMARY KEY,
    root_path TEXT NOT NULL,
    started_at TEXT,
    finished_at TEXT,
    projects_found INTEGER DEFAULT 0,
    projects_added INTEGER DEFAULT 0,
    projects_updated INTEGER DEFAULT 0,
    errors INTEGER DEFAULT 0,
    message TEXT
);

CREATE TABLE IF NOT EXISTS search_presets (
    id INTEGER PRIMARY KEY,
    name TEXT UNIQUE NOT NULL,
    query TEXT,
    filters TEXT,
    sort_column TEXT,
    sort_descending BOOLEAN DEFAULT 0,
    created_at TEXT DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS app_settings (
    key TEXT PRIMARY KEY,
    value TEXT
);

CREATE INDEX IF NOT EXISTS idx_projects_project_name ON projects(project_name);
CREATE INDEX IF NOT EXISTS idx_projects_customer ON projects(customer);
CREATE INDEX IF NOT EXISTS idx_projects_scam_version ON projects(scam_version);
CREATE INDEX IF NOT EXISTS idx_projects_machine ON projects(machine);
CREATE INDEX IF NOT EXISTS idx_projects_material ON projects(material);
CREATE INDEX IF NOT EXISTS idx_projects_has_5axis ON projects(has_5axis);
CREATE INDEX IF NOT EXISTS idx_projects_modified_date ON projects(modified_date);
CREATE INDEX IF NOT EXISTS idx_projects_file_size ON projects(file_size);
";

/// External-content FTS5 index over `projects`, kept in sync by triggers.
const FTS: &str = "
CREATE VIRTUAL TABLE IF NOT EXISTS projects_fts USING fts5(
    project_name, customer, file_name, machine, post_processor, material,
    raw_stock_type, version_info,
    content='projects', content_rowid='id'
);

CREATE TRIGGER IF NOT EXISTS projects_ai AFTER INSERT ON projects BEGIN
    INSERT INTO projects_fts(rowid, project_name, customer, file_name, machine, post_processor, material, raw_stock_type, version_info)
    VALUES (new.id, new.project_name, new.customer, new.file_name, new.machine, new.post_processor, new.material, new.raw_stock_type, new.version_info);
END;

CREATE TRIGGER IF NOT EXISTS projects_ad AFTER DELETE ON projects BEGIN
    INSERT INTO projects_fts(projects_fts, rowid, project_name, customer, file_name, machine, post_processor, material, raw_stock_type, version_info)
    VALUES ('delete', old.id, old.project_name, old.customer, old.file_name, old.machine, old.post_processor, old.material, old.raw_stock_type, old.version_info);
END;

CREATE TRIGGER IF NOT EXISTS projects_au AFTER UPDATE ON projects BEGIN
    INSERT INTO projects_fts(projects_fts, rowid, project_name, customer, file_name, machine, post_processor, material, raw_stock_type, version_info)
    VALUES ('delete', old.id, old.project_name, old.customer, old.file_name, old.machine, old.post_processor, old.material, old.raw_stock_type, old.version_info);
    INSERT INTO projects_fts(rowid, project_name, customer, file_name, machine, post_processor, material, raw_stock_type, version_info)
    VALUES (new.id, new.project_name, new.customer, new.file_name, new.machine, new.post_processor, new.material, new.raw_stock_type, new.version_info);
END;
";

const V3_DETAILS: &str = "
ALTER TABLE projects ADD COLUMN rotary_axes TEXT;
ALTER TABLE projects ADD COLUMN axes INTEGER;
ALTER TABLE projects ADD COLUMN extractor_version INTEGER;
ALTER TABLE tools ADD COLUMN tool_type TEXT;
ALTER TABLE tools ADD COLUMN holder TEXT;
ALTER TABLE tools ADD COLUMN corner_radius REAL;
ALTER TABLE tools ADD COLUMN flutes INTEGER;
ALTER TABLE tools ADD COLUMN source TEXT;
CREATE INDEX IF NOT EXISTS idx_operations_project_id ON operations(project_id);
CREATE INDEX IF NOT EXISTS idx_tools_project_id ON tools(project_id);
CREATE INDEX IF NOT EXISTS idx_projects_axes ON projects(axes);
";

/// Sizes are JSON `[x, y, z]`; rows extracted before v4 keep NULLs until the
/// next scan re-extracts them (the extractor version changed with it).
const V4_PART_AND_PROGRAMS: &str = "
ALTER TABLE projects ADD COLUMN model_path TEXT;
ALTER TABLE projects ADD COLUMN units TEXT;
ALTER TABLE projects ADD COLUMN stock_size TEXT;
ALTER TABLE projects ADD COLUMN part_size TEXT;
ALTER TABLE operations ADD COLUMN setup TEXT;
ALTER TABLE operations ADD COLUMN kind TEXT;
ALTER TABLE operations ADD COLUMN tool_number INTEGER;
ALTER TABLE operations ADD COLUMN min_z REAL;
ALTER TABLE operations ADD COLUMN spindle INTEGER;
ALTER TABLE tools ADD COLUMN cutting_length REAL;
ALTER TABLE tools ADD COLUMN total_length REAL;
ALTER TABLE tools ADD COLUMN stick_out REAL;
ALTER TABLE tools ADD COLUMN uses INTEGER;
ALTER TABLE tools ADD COLUMN min_z REAL;
";

/// `CamAdapter::id` of the project's system. Everything indexed before this
/// version is a SolidCAM project.
const V5_SYSTEM: &str = "
ALTER TABLE projects ADD COLUMN system TEXT NOT NULL DEFAULT 'solidcam';
CREATE INDEX IF NOT EXISTS idx_projects_system ON projects(system);
";

const V6_SETUPS: &str = "ALTER TABLE projects ADD COLUMN setups TEXT;";

/// The plan is not part of the index: jobs name projects by path, without a
/// foreign key, so clearing the index or a new scan leaves them alone. A job in
/// a setup also has the setup's machine; `plan.rs` keeps the two in step.
const V7_PLAN: &str = "
CREATE TABLE machines (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL CHECK (trim(name) != ''),
    kind TEXT NOT NULL DEFAULT '',
    project_names TEXT NOT NULL DEFAULT '[]',
    pockets INTEGER,
    note TEXT NOT NULL DEFAULT '',
    position INTEGER NOT NULL
);
CREATE TABLE machine_setups (
    id INTEGER PRIMARY KEY,
    machine_id INTEGER NOT NULL REFERENCES machines(id),
    name TEXT NOT NULL DEFAULT '',
    mode TEXT NOT NULL DEFAULT '',
    note TEXT NOT NULL DEFAULT '',
    position INTEGER NOT NULL
);
CREATE TABLE jobs (
    id INTEGER PRIMARY KEY,
    machine_id INTEGER REFERENCES machines(id),
    setup_id INTEGER REFERENCES machine_setups(id),
    project_path TEXT NOT NULL DEFAULT '',
    project_name TEXT NOT NULL DEFAULT '',
    program TEXT NOT NULL DEFAULT '',
    quantity INTEGER,
    part_seconds INTEGER,
    setup_seconds INTEGER,
    due TEXT NOT NULL DEFAULT '',
    note TEXT NOT NULL DEFAULT '',
    pinned INTEGER NOT NULL DEFAULT 0,
    done_at TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL,
    position INTEGER NOT NULL,
    CHECK (setup_id IS NULL OR machine_id IS NOT NULL),
    CHECK (pinned = 0 OR (machine_id IS NOT NULL AND done_at = ''))
);
CREATE INDEX idx_machine_setups_machine ON machine_setups(machine_id);
CREATE INDEX idx_jobs_machine ON jobs(machine_id);
CREATE INDEX idx_jobs_setup ON jobs(setup_id);
";

/// JSON `[{"kind": "FTP", "address": "192.168.1.20:21"}]`.
const V8_ENDPOINTS: &str = "ALTER TABLE machines ADD COLUMN endpoints TEXT NOT NULL DEFAULT '[]';";

/// Drop and recreate the FTS index and its triggers, then repopulate it.
pub(crate) const REBUILD_FTS: &str = "
DROP TRIGGER IF EXISTS projects_ai;
DROP TRIGGER IF EXISTS projects_ad;
DROP TRIGGER IF EXISTS projects_au;
DROP TABLE IF EXISTS projects_fts;
";

fn rebuild_fts(tx: &Transaction) -> rusqlite::Result<()> {
    tx.execute_batch(REBUILD_FTS)?;
    tx.execute_batch(FTS)?;
    tx.execute_batch("INSERT INTO projects_fts(projects_fts) VALUES('rebuild');")
}

/// v2: databases from before customer names lack the column.
fn ensure_customer_column(tx: &Transaction) -> HookResult {
    let present = tx
        .prepare("SELECT 1 FROM pragma_table_info('projects') WHERE name = 'customer'")?
        .exists([])?;
    if !present {
        tx.execute_batch("ALTER TABLE projects ADD COLUMN customer TEXT;")?;
        rebuild_fts(tx)?;
    }
    Ok(())
}

fn v1_base(tx: &Transaction) -> HookResult {
    tx.execute_batch(FTS)?;
    Ok(())
}

pub(crate) fn migrations() -> Migrations<'static> {
    Migrations::new(vec![
        M::up_with_hook(V1_BASE, v1_base),
        M::up_with_hook("", ensure_customer_column),
        M::up(V3_DETAILS),
        M::up(V4_PART_AND_PROGRAMS),
        M::up(V5_SYSTEM),
        M::up(V6_SETUPS),
        M::up(V7_PLAN),
        M::up(V8_ENDPOINTS),
    ])
}

#[cfg(test)]
mod tests {
    #[test]
    fn migrations_are_valid() {
        super::migrations().validate().unwrap();
    }
}
