//! CAM-workshop index database (SQLite with FTS5).
//!
//! - [`Database`] opens or creates the index, applies schema migrations and
//!   exposes projects, search, settings and scan history.
//! - [`index::run`] is the scan pipeline: discovery, parallel extraction and
//!   batched writes, with progress events and cancellation.
//! - [`plan`] holds the machines of the shop and their jobs, which are not
//!   part of the index and outlive it.
//!
//! Databases created by the former Python version (schema v2) are backed up
//! next to the file (`*.bak-v2`) and migrated in place; later versions only add
//! tables, columns and indexes.

pub mod address;
mod db;
mod error;
pub mod export;
pub mod index;
pub mod plan;
mod projects;
mod schema;
pub mod search;
pub mod settings;

pub use db::{Database, FilterOptions, Statistics};
pub use error::{DbError, Result};
pub use projects::{Detail, OperationRow, ProjectDetails, ProjectRow, ToolRow, UpsertOutcome};
pub use schema::SCHEMA_VERSION;
