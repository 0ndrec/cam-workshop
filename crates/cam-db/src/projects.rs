//! Writing extracted projects and reading them back.

use std::collections::HashMap;

use cam_core::extract::Aliases;
use cam_core::model::CamProject;
use cam_core::patterns::PatternSet;
use rusqlite::types::ToSql;
use rusqlite::{OptionalExtension, Row, Statement, named_params};
use serde::Serialize;

use crate::db::Database;
use crate::error::Result;

/// Whether an upsert created or replaced a project row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpsertOutcome {
    /// It is new; its number in the index.
    Inserted(i64),
    /// It replaced the one with this number.
    Updated(i64),
}

impl UpsertOutcome {
    /// Its number in the index.
    #[must_use]
    pub fn id(self) -> i64 {
        match self {
            UpsertOutcome::Inserted(id) | UpsertOutcome::Updated(id) => id,
        }
    }
}

/// A detail of a project that a rule can find or an alias rename, and a
/// column of the index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Detail {
    /// The customer.
    Customer,
    /// The machine.
    Machine,
    /// The material.
    Material,
    /// The post-processor.
    PostProcessor,
    /// The type of the stock.
    StockType,
}

impl Detail {
    /// Every detail.
    pub const ALL: [Detail; 5] = [
        Detail::Customer,
        Detail::Machine,
        Detail::Material,
        Detail::PostProcessor,
        Detail::StockType,
    ];

    /// Its name in the index and in the settings (`field_patterns`).
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Detail::Customer => "customer",
            Detail::Machine => "machine",
            Detail::Material => "material",
            Detail::PostProcessor => "post_processor",
            Detail::StockType => "raw_stock_type",
        }
    }
}

/// A project as listed in search results.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ProjectRow {
    /// Its number in the index.
    pub id: i64,
    /// Path of its file or folder.
    pub file_path: String,
    /// Its name.
    pub project_name: String,
    /// The customer, here as below empty when not found.
    pub customer: String,
    /// The CAM system's name and version (`SolidCAM 2024SP3 …`).
    pub cam_version: String,
    /// The machine it is made for.
    pub machine: String,
    /// The post-processor of its programs.
    pub post_processor: String,
    /// The material of the stock.
    pub material: String,
    /// What kind of stock it is.
    pub raw_stock_type: String,
    /// `None` when not read ([`is_plain_file`](Self::is_plain_file)).
    pub total_operations: Option<i64>,
    /// It is a 5-axis job.
    pub has_5axis: bool,
    /// 3, 4 or 5; `None` when not read, and for rows not yet re-indexed since
    /// schema v3.
    pub axes: Option<u8>,
    /// It is one file, not a folder.
    pub is_compressed: bool,
    /// Size in bytes, of all files of a folder.
    pub file_size: i64,
    /// Local time, ISO 8601 without zone.
    pub modified_date: String,
    /// Path of the part's model inside the project; empty without one.
    pub target_stl: String,
    /// Why it could not be read whole; empty when it was.
    pub error: String,
    /// `CamAdapter::id` of its CAM system (`solidcam`).
    pub system: String,
}

impl ProjectRow {
    /// Whether it is a file of no CAM system, whose operations, tools, setups
    /// and axes are not read (`CamProject::plain_file`).
    #[must_use]
    pub fn is_plain_file(&self) -> bool {
        self.total_operations.is_none()
    }
}

/// Every stored detail of one project.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ProjectDetails {
    /// What the list shows of it.
    pub row: ProjectRow,
    /// The text of its `Version.info`, or the comments of a plain file.
    pub version_info: String,
    /// The text of its checkpoint file.
    pub checkpoint_data: String,
    /// The text of the notes about its geometry files.
    pub gem_tooltip_info: String,
    /// The readable text of its `M.TAB`.
    pub m_tab_data: String,
    /// The rotary axes that move: `AB`.
    pub rotary_axes: String,
    /// Paths of the CAD files inside the project.
    pub cad_files: Vec<String>,
    /// Paths of the SolidWorks files inside the project.
    pub solidworks_files: Vec<String>,
    /// The operation folders (`JA#####`).
    pub ja_folders: Vec<String>,
    /// When it came into the index.
    pub created_at: String,
    /// When it was read last.
    pub updated_at: String,
    /// Where the CAD model was when the project was saved.
    pub model_path: String,
    /// `mm` or `inch`; empty when unknown.
    pub units: String,
    /// Size (X, Y, Z) of the stock, when known.
    pub stock_size: Option<[f64; 3]>,
    /// Size (X, Y, Z) of the finished part, when known.
    pub part_size: Option<[f64; 3]>,
    /// The setups by name; empty when the project does not say.
    pub setups: Vec<String>,
}

/// A tool of a project; see [`ToolData`](cam_core::model::ToolData).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ToolRow {
    /// The number it is called by (`T5`).
    pub tool_number: i64,
    /// Diameter, in the units of the project as all its lengths.
    pub diameter: Option<f64>,
    /// Its name.
    pub name: String,
    /// File it was read from.
    pub file_name: String,
    /// Cutter type: `END MILL`.
    pub tool_type: String,
    /// Holder.
    pub holder: String,
    /// Corner radius.
    pub corner_radius: Option<f64>,
    /// Number of flutes.
    pub flutes: Option<i64>,
    /// [`ToolSource::as_str`](cam_core::model::ToolSource::as_str) of where it
    /// was read.
    pub source: String,
    /// Cutting length (CL).
    pub cutting_length: Option<f64>,
    /// Overall length.
    pub total_length: Option<f64>,
    /// Outside holder length (OHL).
    pub stick_out: Option<f64>,
    /// Operations that use the tool; `None` when the programs do not say.
    pub uses: Option<i64>,
    /// Lowest Z it reaches in the programs.
    pub min_z: Option<f64>,
}

/// An operation of a project; see
/// [`OperationData`](cam_core::model::OperationData).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct OperationRow {
    /// Its name in the CAM tree.
    pub job_name: String,
    /// Machining time: `0:02:18`.
    pub time_total: String,
    /// Length of the tool path.
    pub length_total: f64,
    /// The part of the time spent moving in X and Y.
    pub time_xy: String,
    /// The part of the length in X and Y.
    pub length_xy: f64,
    /// Lowest corner (X, Y, Z) of the space the tool moves in, when
    /// [known](Self::has_extent).
    pub bbox_min: [f64; 3],
    /// Highest corner (X, Y, Z) of it.
    pub bbox_max: [f64; 3],
    /// The setup it is in; empty when the project does not say.
    pub setup: String,
    /// As the post names it: `PROFILE`, `DRILL`, …
    pub kind: String,
    /// The tool it uses.
    pub tool_number: Option<i64>,
    /// Lowest Z it reaches in the program.
    pub min_z: Option<f64>,
    /// Highest spindle speed (`S`).
    pub spindle: Option<i64>,
}

impl OperationRow {
    /// Whether the CAM system gave the space the tool moves in: without it,
    /// both corners are at the origin.
    #[must_use]
    pub fn has_extent(&self) -> bool {
        let pairs = self.bbox_min.iter().zip(&self.bbox_max);
        pairs.into_iter().any(|(min, max)| (max - min).abs() > 0.0)
    }
}

/// Columns of [`ProjectRow`], in [`project_row`] order.
pub(crate) const ROW_COLUMNS: &str = "id, file_path, project_name, customer, scam_version, machine, \
    post_processor, material, raw_stock_type, total_operations, has_5axis, axes, is_compressed, \
    file_size, modified_date, target_stl, error, system";

/// Text column that may be NULL in rows written by older versions.
fn text(row: &Row, idx: usize) -> rusqlite::Result<String> {
    Ok(row.get::<_, Option<String>>(idx)?.unwrap_or_default())
}

pub(crate) fn project_row(row: &Row) -> rusqlite::Result<ProjectRow> {
    Ok(ProjectRow {
        id: row.get(0)?,
        file_path: text(row, 1)?,
        project_name: text(row, 2)?,
        customer: text(row, 3)?,
        cam_version: text(row, 4)?,
        machine: text(row, 5)?,
        post_processor: text(row, 6)?,
        material: text(row, 7)?,
        raw_stock_type: text(row, 8)?,
        total_operations: row.get(9)?,
        has_5axis: row.get::<_, Option<i64>>(10)?.unwrap_or(0) != 0,
        axes: row.get::<_, Option<u8>>(11)?,
        is_compressed: row.get::<_, Option<i64>>(12)?.unwrap_or(0) != 0,
        file_size: row.get::<_, Option<i64>>(13)?.unwrap_or(0),
        modified_date: text(row, 14)?,
        target_stl: text(row, 15)?,
        error: text(row, 16)?,
        system: text(row, 17)?,
    })
}

fn json_list(raw: &str) -> Vec<String> {
    serde_json::from_str(raw).unwrap_or_default()
}

fn json_point(raw: &str) -> [f64; 3] {
    serde_json::from_str(raw).unwrap_or_default()
}

fn json_size(raw: &str) -> Option<[f64; 3]> {
    serde_json::from_str(raw).ok()
}

/// A length stored as NULL when the source gave none (0).
fn length(value: f64) -> Option<f64> {
    (value > 0.0).then_some(value)
}

/// Stored size, date and extractor (system and version) of an indexed project,
/// for incremental scans.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Stamp {
    pub file_size: i64,
    pub modified_date: String,
    pub system: String,
    pub extractor_version: Option<i64>,
}

const INSERT_PROJECT: &str = "
INSERT INTO projects (
    file_path, file_name, file_size, modified_date, project_name, customer, scam_version,
    machine, post_processor, material, raw_stock_type, total_operations, has_5axis,
    is_compressed, source_path, cad_files, solidworks_files, ja_folders, version_info,
    checkpoint_data, gem_tooltip_info, m_tab_data, target_stl, error, rotary_axes, axes,
    system, extractor_version, model_path, units, stock_size, part_size, setups, created_at, updated_at
) VALUES (
    :file_path, :project_name, :file_size, :modified_date, :project_name, :customer, :version,
    :machine, :post_processor, :material, :raw_stock_type, :total_operations, :has_5axis,
    :is_compressed, :file_path, :cad_files, :solidworks_files, :ja_folders, :version_info,
    :checkpoint_data, :gem_tooltip_info, :m_tab_data, :target_stl, :error, :rotary_axes, :axes,
    :system, :extractor_version, :model_path, :units, :stock_size, :part_size, :setups, :now, :now
)";

const UPDATE_PROJECT: &str = "
UPDATE projects SET
    file_name = :project_name, file_size = :file_size, modified_date = :modified_date,
    project_name = :project_name, customer = :customer, scam_version = :version,
    machine = :machine, post_processor = :post_processor, material = :material,
    raw_stock_type = :raw_stock_type, total_operations = :total_operations,
    has_5axis = :has_5axis, is_compressed = :is_compressed, source_path = :file_path,
    cad_files = :cad_files, solidworks_files = :solidworks_files, ja_folders = :ja_folders,
    version_info = :version_info, checkpoint_data = :checkpoint_data,
    gem_tooltip_info = :gem_tooltip_info, m_tab_data = :m_tab_data, target_stl = :target_stl,
    error = :error, rotary_axes = :rotary_axes, axes = :axes,
    system = :system, extractor_version = :extractor_version, model_path = :model_path, units = :units,
    stock_size = :stock_size, part_size = :part_size, setups = :setups, updated_at = :now
WHERE file_path = :file_path";

/// Write the operations and tools of project `id`.
fn write_children(
    id: i64,
    p: &CamProject,
    add_op: &mut Statement,
    add_tool: &mut Statement,
) -> Result<()> {
    for op in p.operations.values() {
        add_op.execute(rusqlite::params![
            id,
            op.job_name,
            op.time_total,
            op.length_total,
            op.time_xy,
            op.length_xy,
            serde_json::to_string(&op.bbox_min)?,
            serde_json::to_string(&op.bbox_max)?,
            op.setup,
            op.kind,
            op.tool_number,
            op.min_z,
            op.spindle,
        ])?;
    }
    for t in &p.tools {
        add_tool.execute(rusqlite::params![
            id,
            t.tool_number,
            t.diameter,
            t.name,
            t.file_name,
            t.tool_type,
            t.holder,
            t.corner_radius,
            t.flutes,
            t.source.as_str(),
            length(t.cutting_length),
            length(t.total_length),
            length(t.stick_out),
            t.uses,
            t.min_z,
        ])?;
    }
    Ok(())
}

impl Database {
    /// Insert or replace projects (keyed by source path) with their operations
    /// and tools, all in one transaction.
    ///
    /// # Errors
    ///
    /// If the database cannot be written; then none of `projects` is.
    pub fn upsert_projects(&mut self, projects: &[CamProject]) -> Result<Vec<UpsertOutcome>> {
        let now = now_iso();
        let tx = self.conn.transaction()?;
        let mut outcomes = Vec::with_capacity(projects.len());
        {
            let mut find = tx.prepare_cached("SELECT id FROM projects WHERE file_path = ?1")?;
            let mut insert = tx.prepare_cached(INSERT_PROJECT)?;
            let mut update = tx.prepare_cached(UPDATE_PROJECT)?;
            let mut clear_ops =
                tx.prepare_cached("DELETE FROM operations WHERE project_id = ?1")?;
            let mut clear_tools = tx.prepare_cached("DELETE FROM tools WHERE project_id = ?1")?;
            let mut add_op = tx.prepare_cached(
                "INSERT INTO operations (project_id, job_name, time_total, length_total, time_xy, length_xy, bbox_min, bbox_max,
                                         setup, kind, tool_number, min_z, spindle)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            )?;
            let mut add_tool = tx.prepare_cached(
                "INSERT INTO tools (project_id, tool_number, diameter, name, file_name, tool_type, holder, corner_radius, flutes, source,
                                    cutting_length, total_length, stick_out, uses, min_z)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
            )?;

            for p in projects {
                let cad_files = serde_json::to_string(&p.cad_files)?;
                let solidworks_files = serde_json::to_string(&p.solidworks_files)?;
                let ja_folders = serde_json::to_string(&p.ja_folders)?;
                let setups = serde_json::to_string(&p.setups)?;
                let rotary_axes = p.rotary_axes.to_string();
                let file_size = i64::try_from(p.file_size).unwrap_or(i64::MAX);
                let total_operations = p.operation_count();
                let has_5axis = (!p.plain_file).then_some(p.has_5axis);
                let axes = p.axes();
                let stock_size = p
                    .stock_size
                    .map(|s| serde_json::to_string(&s))
                    .transpose()?;
                let part_size = p.part_size.map(|s| serde_json::to_string(&s)).transpose()?;
                let params: &[(&str, &dyn ToSql)] = named_params! {
                    ":file_path": p.source_path,
                    ":project_name": p.project_name,
                    ":file_size": file_size,
                    ":modified_date": p.modified_date,
                    ":customer": p.customer,
                    ":version": p.cam_version,
                    ":machine": p.machine,
                    ":post_processor": p.post_processor,
                    ":material": p.material,
                    ":raw_stock_type": p.raw_stock_type,
                    ":total_operations": total_operations,
                    ":has_5axis": has_5axis,
                    ":is_compressed": p.is_compressed,
                    ":cad_files": cad_files,
                    ":solidworks_files": solidworks_files,
                    ":ja_folders": ja_folders,
                    ":version_info": p.version_info,
                    ":checkpoint_data": p.checkpoint_data,
                    ":gem_tooltip_info": p.gem_tooltip_info,
                    ":m_tab_data": p.m_tab_data,
                    ":target_stl": p.target_stl.as_deref().unwrap_or(""),
                    ":error": p.error.as_deref().unwrap_or(""),
                    ":rotary_axes": rotary_axes,
                    ":axes": axes,
                    ":system": p.system,
                    ":extractor_version": p.extractor_version,
                    ":model_path": p.model_path,
                    ":units": p.units,
                    ":stock_size": stock_size,
                    ":part_size": part_size,
                    ":setups": setups,
                    ":now": now,
                };
                let existing: Option<i64> =
                    find.query_row([&p.source_path], |r| r.get(0)).optional()?;
                let outcome = if let Some(id) = existing {
                    update.execute(params)?;
                    clear_ops.execute([id])?;
                    clear_tools.execute([id])?;
                    UpsertOutcome::Updated(id)
                } else {
                    insert.execute(params)?;
                    UpsertOutcome::Inserted(tx.last_insert_rowid())
                };
                let id = outcome.id();
                write_children(id, p, &mut add_op, &mut add_tool)?;
                outcomes.push(outcome);
            }
        }
        tx.commit()?;
        Ok(outcomes)
    }

    /// Recompute every project's customer from its path with `patterns`, then
    /// `aliases` (customer names depend only on the path, so no re-scan is
    /// needed). Returns the number of projects whose customer changed.
    ///
    /// # Errors
    ///
    /// If the database cannot be written.
    pub fn apply_customer_names(
        &mut self,
        patterns: &PatternSet,
        aliases: &Aliases,
    ) -> Result<usize> {
        self.rewrite_column("customer", |path, _| {
            patterns
                .customer_name(path)
                .map_or_default(|name| aliases.apply(&name).to_string())
        })
    }

    /// Rename machines with `aliases` in the stored projects. Returns the
    /// number of projects that changed.
    ///
    /// # Errors
    ///
    /// If the database cannot be written.
    pub fn apply_machine_aliases(&mut self, aliases: &Aliases) -> Result<usize> {
        self.rewrite_column("machine", |_, machine| aliases.apply(machine).to_string())
    }

    /// Set `column` of every project to `value(path, current)` in one
    /// transaction; the FTS index follows through its triggers.
    fn rewrite_column(
        &mut self,
        column: &'static str,
        value: impl Fn(&str, &str) -> String,
    ) -> Result<usize> {
        let tx = self.conn.transaction()?;
        let mut changed = 0;
        {
            let mut read = tx.prepare(&format!("SELECT id, file_path, {column} FROM projects"))?;
            let rows: Vec<(i64, String, String)> = read
                .query_map([], |r| Ok((r.get(0)?, text(r, 1)?, text(r, 2)?)))?
                .collect::<rusqlite::Result<_>>()?;
            let mut write =
                tx.prepare(&format!("UPDATE projects SET {column} = ?1 WHERE id = ?2"))?;
            for (id, path, old) in rows {
                let new = value(&path, &old);
                if new != old {
                    write.execute(rusqlite::params![new, id])?;
                    changed += 1;
                }
            }
        }
        tx.commit()?;
        Ok(changed)
    }

    /// Delete projects by path in one transaction; returns how many existed.
    ///
    /// # Errors
    ///
    /// If the database cannot be written.
    pub fn delete_projects(&mut self, paths: &[String]) -> Result<usize> {
        let tx = self.conn.transaction()?;
        let mut deleted = 0;
        {
            let mut delete = tx.prepare("DELETE FROM projects WHERE file_path = ?1")?;
            for path in paths {
                deleted += delete.execute([path])?;
            }
        }
        tx.commit()?;
        Ok(deleted)
    }

    /// Paths of indexed projects, by name (for previews in the settings).
    ///
    /// # Errors
    ///
    /// If the database cannot be read.
    pub fn project_paths(&self, limit: usize) -> Result<Vec<String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT file_path FROM projects ORDER BY project_name, id LIMIT ?1")?;
        let paths = stmt
            .query_map([limit], |r| text(r, 0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(paths)
    }

    /// `(project name, stored text)` of indexed projects: the version,
    /// checkpoint, GEM tooltip and machine table text that field rules read.
    ///
    /// # Errors
    ///
    /// If the database cannot be read.
    pub fn field_samples(&self, limit: usize) -> Result<Vec<(String, String)>> {
        let mut stmt = self.conn.prepare(
            "SELECT project_name, version_info, checkpoint_data, gem_tooltip_info, m_tab_data
             FROM projects ORDER BY project_name, id LIMIT ?1",
        )?;
        let samples = stmt
            .query_map([limit], |r| {
                let parts = [text(r, 1)?, text(r, 2)?, text(r, 3)?, text(r, 4)?];
                let text: Vec<String> = parts.into_iter().filter(|p| !p.is_empty()).collect();
                Ok((self::text(r, 0)?, text.join("\n")))
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(samples)
    }

    /// The values of `detail` in the index, and how many projects have each.
    ///
    /// # Errors
    ///
    /// If the database cannot be read.
    pub fn detail_counts(&self, detail: Detail) -> Result<Vec<(String, usize)>> {
        let column = detail.key();
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {column}, COUNT(*) FROM projects WHERE {column} IS NOT NULL AND {column} != ''
             GROUP BY {column} ORDER BY {column}"
        ))?;
        let counts = stmt
            .query_map([], |r| Ok((text(r, 0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(counts)
    }

    /// The id of the project at `file_path`, if it is indexed.
    ///
    /// # Errors
    ///
    /// If the database cannot be read.
    pub fn project_id(&self, file_path: &str) -> Result<Option<i64>> {
        Ok(self
            .conn
            .query_row(
                "SELECT id FROM projects WHERE file_path = ?1",
                [file_path],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Ids of the projects named `name` (any case), the latest modified first.
    ///
    /// # Errors
    ///
    /// If the database cannot be read.
    pub fn projects_named(&self, name: &str) -> Result<Vec<i64>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT id FROM projects WHERE project_name = ?1 COLLATE NOCASE \
             ORDER BY modified_date DESC, id DESC",
        )?;
        let ids = statement
            .query_map([name], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(ids)
    }

    /// Everything the index has about one project; `None` when it is gone.
    ///
    /// # Errors
    ///
    /// If the database cannot be read.
    pub fn project(&self, id: i64) -> Result<Option<ProjectDetails>> {
        let sql = format!(
            "SELECT {ROW_COLUMNS}, version_info, checkpoint_data, gem_tooltip_info, m_tab_data, \
             rotary_axes, cad_files, solidworks_files, ja_folders, created_at, updated_at, \
             model_path, units, stock_size, part_size, setups \
             FROM projects WHERE id = ?1"
        );
        Ok(self
            .conn
            .query_row(&sql, [id], |r| {
                Ok(ProjectDetails {
                    row: project_row(r)?,
                    version_info: text(r, 18)?,
                    checkpoint_data: text(r, 19)?,
                    gem_tooltip_info: text(r, 20)?,
                    m_tab_data: text(r, 21)?,
                    rotary_axes: text(r, 22)?,
                    cad_files: json_list(&text(r, 23)?),
                    solidworks_files: json_list(&text(r, 24)?),
                    ja_folders: json_list(&text(r, 25)?),
                    created_at: text(r, 26)?,
                    updated_at: text(r, 27)?,
                    model_path: text(r, 28)?,
                    units: text(r, 29)?,
                    stock_size: json_size(&text(r, 30)?),
                    part_size: json_size(&text(r, 31)?),
                    setups: json_list(&text(r, 32)?),
                })
            })
            .optional()?)
    }

    /// Tools of a project, by tool number.
    ///
    /// # Errors
    ///
    /// If the database cannot be read.
    pub fn tools(&self, project_id: i64) -> Result<Vec<ToolRow>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT tool_number, diameter, name, file_name, tool_type, holder, corner_radius, flutes, source,
                    cutting_length, total_length, stick_out, uses, min_z
             FROM tools WHERE project_id = ?1 ORDER BY tool_number, id",
        )?;
        let rows = stmt
            .query_map([project_id], |r| {
                Ok(ToolRow {
                    tool_number: r.get::<_, Option<i64>>(0)?.unwrap_or(0),
                    diameter: r.get(1)?,
                    name: text(r, 2)?,
                    file_name: text(r, 3)?,
                    tool_type: text(r, 4)?,
                    holder: text(r, 5)?,
                    corner_radius: r.get(6)?,
                    flutes: r.get(7)?,
                    source: text(r, 8)?,
                    cutting_length: r.get(9)?,
                    total_length: r.get(10)?,
                    stick_out: r.get(11)?,
                    uses: r.get(12)?,
                    min_z: r.get(13)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    /// Operations of a project, in extraction order.
    ///
    /// # Errors
    ///
    /// If the database cannot be read.
    pub fn operations(&self, project_id: i64) -> Result<Vec<OperationRow>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT job_name, time_total, length_total, time_xy, length_xy, bbox_min, bbox_max,
                    setup, kind, tool_number, min_z, spindle
             FROM operations WHERE project_id = ?1 ORDER BY id",
        )?;
        let rows = stmt
            .query_map([project_id], |r| {
                Ok(OperationRow {
                    job_name: text(r, 0)?,
                    time_total: text(r, 1)?.trim().to_string(),
                    length_total: r.get::<_, Option<f64>>(2)?.unwrap_or(0.0),
                    time_xy: text(r, 3)?.trim().to_string(),
                    length_xy: r.get::<_, Option<f64>>(4)?.unwrap_or(0.0),
                    bbox_min: json_point(&text(r, 5)?),
                    bbox_max: json_point(&text(r, 6)?),
                    setup: text(r, 7)?,
                    kind: text(r, 8)?,
                    tool_number: r.get(9)?,
                    min_z: r.get(10)?,
                    spindle: r.get(11)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    /// [`Stamp`] of every indexed project, by path.
    pub(crate) fn stamps(&self) -> Result<HashMap<String, Stamp>> {
        let mut stmt = self.conn.prepare(
            "SELECT file_path, file_size, modified_date, system, extractor_version FROM projects",
        )?;
        let stamps = stmt
            .query_map([], |r| {
                Ok((
                    text(r, 0)?,
                    Stamp {
                        file_size: r.get::<_, Option<i64>>(1)?.unwrap_or(-1),
                        modified_date: text(r, 2)?,
                        system: text(r, 3)?,
                        extractor_version: r.get(4)?,
                    },
                ))
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(stamps)
    }
}

pub(crate) fn now_iso() -> String {
    chrono::Local::now()
        .format("%Y-%m-%dT%H:%M:%S%.6f")
        .to_string()
}
