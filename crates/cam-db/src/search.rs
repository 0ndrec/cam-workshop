//! Full-text search with structured filters and sorting.

use std::fmt::Write as _;

use rusqlite::params_from_iter;
use rusqlite::types::Value;
use serde::{Deserialize, Serialize};

use crate::db::Database;
use crate::error::Result;
use crate::projects::{ProjectRow, ROW_COLUMNS, project_row};

/// Structured filters.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Filters {
    /// `CamAdapter::id` of the CAM system (`solidcam`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system: Option<String>,
    /// Substring of the CAM system's version.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Substring of the machine.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    /// Substring of the material.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub material: Option<String>,
    /// Substring of the customer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub customer: Option<String>,
    /// 5-axis jobs only, or all others.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub has_5axis: Option<bool>,
    /// At least this many axes (4 = 4- and 5-axis jobs).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_axes: Option<u8>,
    /// Projects of one file only, or folders only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_compressed: Option<bool>,
    /// Inclusive bounds on the ISO modification date.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date_from: Option<String>,
    /// The last date; see [`date_from`](Self::date_from).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date_to: Option<String>,
    /// Inclusive bounds on the size in bytes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size_min: Option<i64>,
    /// The largest size; see [`size_min`](Self::size_min).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size_max: Option<i64>,
}

/// Sortable columns (a whitelist: column names never come from user input).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum SortColumn {
    /// By number in the index.
    Id,
    /// By path.
    FilePath,
    /// By file name.
    FileName,
    /// By size.
    FileSize,
    /// By date of the last change.
    ModifiedDate,
    /// By name.
    #[default]
    ProjectName,
    /// By customer.
    Customer,
    /// By CAM system and version.
    CamVersion,
    /// By machine.
    Machine,
    /// By post-processor.
    PostProcessor,
    /// By material.
    Material,
    /// By type of the stock.
    RawStockType,
    /// By number of operations.
    TotalOperations,
    /// By being a 5-axis job.
    Has5Axis,
    /// By number of axes.
    Axes,
    /// By being one file.
    IsCompressed,
    /// By when it came into the index.
    CreatedAt,
    /// By when it was read last.
    UpdatedAt,
}

impl SortColumn {
    /// Every column.
    pub const ALL: [SortColumn; 18] = [
        SortColumn::Id,
        SortColumn::FilePath,
        SortColumn::FileName,
        SortColumn::FileSize,
        SortColumn::ModifiedDate,
        SortColumn::ProjectName,
        SortColumn::Customer,
        SortColumn::CamVersion,
        SortColumn::Machine,
        SortColumn::PostProcessor,
        SortColumn::Material,
        SortColumn::RawStockType,
        SortColumn::TotalOperations,
        SortColumn::Has5Axis,
        SortColumn::Axes,
        SortColumn::IsCompressed,
        SortColumn::CreatedAt,
        SortColumn::UpdatedAt,
    ];

    /// Column name in the `projects` table.
    #[must_use]
    pub fn column(self) -> &'static str {
        match self {
            SortColumn::Id => "id",
            SortColumn::FilePath => "file_path",
            SortColumn::FileName => "file_name",
            SortColumn::FileSize => "file_size",
            SortColumn::ModifiedDate => "modified_date",
            SortColumn::ProjectName => "project_name",
            SortColumn::Customer => "customer",
            SortColumn::CamVersion => "scam_version",
            SortColumn::Machine => "machine",
            SortColumn::PostProcessor => "post_processor",
            SortColumn::Material => "material",
            SortColumn::RawStockType => "raw_stock_type",
            SortColumn::TotalOperations => "total_operations",
            SortColumn::Has5Axis => "has_5axis",
            SortColumn::Axes => "axes",
            SortColumn::IsCompressed => "is_compressed",
            SortColumn::CreatedAt => "created_at",
            SortColumn::UpdatedAt => "updated_at",
        }
    }

    /// The column called `name` in the `projects` table.
    #[must_use]
    pub fn from_column(name: &str) -> Option<SortColumn> {
        Self::ALL.into_iter().find(|c| c.column() == name)
    }
}

/// What to list, and in which order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchQuery {
    /// Free text: every word must occur (as a prefix) in an indexed field.
    pub text: String,
    /// What the projects must be.
    pub filters: Filters,
    /// What they are sorted by.
    pub sort: SortColumn,
    /// The highest first.
    pub descending: bool,
    /// `None` = all matches.
    pub limit: Option<u32>,
}

/// Turn free text into an FTS5 query.
///
/// Punctuation separates words, every word becomes a quoted prefix term (`"10012"* "haas"*`), so FTS5 keywords and
/// syntax characters in the input cannot break the query. `None` if no words.
#[must_use]
pub fn fts_query(text: &str) -> Option<String> {
    const SEPARATORS: &str = "\".:,;*+-/^$@()[]<>";
    let mut out = String::new();
    for word in text
        .split(|c: char| c.is_whitespace() || SEPARATORS.contains(c))
        .filter(|w| !w.is_empty())
    {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push('"');
        out.push_str(word);
        out.push_str("\"*");
    }
    (!out.is_empty()).then_some(out)
}

/// `%value%` for LIKE with `%`, `_` and `\` escaped (used with `ESCAPE '\'`).
fn like_contains(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('%');
    for c in value.chars() {
        if matches!(c, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('%');
    out
}

impl Database {
    /// The projects `query` finds, in its order.
    ///
    /// # Errors
    ///
    /// If the database cannot be read.
    pub fn search(&self, query: &SearchQuery) -> Result<Vec<ProjectRow>> {
        let mut conditions: Vec<&str> = Vec::new();
        let mut params: Vec<Value> = Vec::new();
        if let Some(fts) = fts_query(&query.text) {
            conditions.push("id IN (SELECT rowid FROM projects_fts WHERE projects_fts MATCH ?)");
            params.push(fts.into());
        }
        let f = &query.filters;
        for (value, condition) in [
            (&f.version, "scam_version LIKE ? ESCAPE '\\'"),
            (&f.machine, "machine LIKE ? ESCAPE '\\'"),
            (&f.material, "material LIKE ? ESCAPE '\\'"),
            (&f.customer, "customer LIKE ? ESCAPE '\\'"),
        ] {
            if let Some(v) = value.as_deref().filter(|v| !v.is_empty()) {
                conditions.push(condition);
                params.push(like_contains(v).into());
            }
        }
        if let Some(system) = f.system.clone().filter(|s| !s.is_empty()) {
            conditions.push("system = ?");
            params.push(system.into());
        }
        for (value, condition) in [
            (f.has_5axis, "has_5axis = ?"),
            (f.is_compressed, "is_compressed = ?"),
        ] {
            if let Some(v) = value {
                conditions.push(condition);
                params.push(i64::from(v).into());
            }
        }
        if let Some(n) = f.min_axes {
            conditions.push("axes >= ?");
            params.push(i64::from(n).into());
        }
        for (value, condition) in [
            (&f.date_from, "modified_date >= ?"),
            (&f.date_to, "modified_date <= ?"),
        ] {
            if let Some(v) = value.clone().filter(|v| !v.is_empty()) {
                conditions.push(condition);
                params.push(v.into());
            }
        }
        for (value, condition) in [
            (f.size_min, "file_size >= ?"),
            (f.size_max, "file_size <= ?"),
        ] {
            if let Some(v) = value {
                conditions.push(condition);
                params.push(v.into());
            }
        }

        let mut sql = format!("SELECT {ROW_COLUMNS} FROM projects");
        if !conditions.is_empty() {
            sql.push_str(" WHERE ");
            sql.push_str(&conditions.join(" AND "));
        }
        let direction = if query.descending { "DESC" } else { "ASC" };
        // `id` makes the order of equal keys deterministic.
        let column = query.sort.column();
        let _ = write!(sql, " ORDER BY {column} {direction}, id ASC");
        if let Some(limit) = query.limit {
            sql.push_str(" LIMIT ?");
            params.push(i64::from(limit).into());
        }

        let mut stmt = self.conn.prepare_cached(&sql)?;
        let rows = stmt
            .query_map(params_from_iter(params), project_row)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fts_queries() {
        assert_eq!(fts_query("10012").as_deref(), Some("\"10012\"*"));
        assert_eq!(
            fts_query("haas OR 5x").as_deref(),
            Some("\"haas\"* \"OR\"* \"5x\"*")
        );
        assert_eq!(
            fts_query("ABC123456-005_REV-C").as_deref(),
            Some("\"ABC123456\"* \"005_REV\"* \"C\"*")
        );
        assert_eq!(fts_query(" ... "), None);
        assert_eq!(fts_query("say \"hi\""), Some("\"say\"* \"hi\"*".into()));
    }

    #[test]
    fn like_escaping() {
        assert_eq!(like_contains("50%_x"), "%50\\%\\_x%");
    }

    #[test]
    fn sort_columns_round_trip() {
        for c in SortColumn::ALL {
            assert_eq!(SortColumn::from_column(c.column()), Some(c));
        }
    }
}
