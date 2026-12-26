//! CAM-workshop core.
//!
//! Turns the projects of CAM systems into a typed [`model::CamProject`]:
//! discovery of projects under root folders ([`scan`]), metadata extraction
//! ([`extract`]), the user-configurable extraction patterns ([`patterns`])
//! and display formatting ([`fmt`]).
//!
//! What differs between CAM systems is behind the ports in [`adapter`]; no
//! system is known here by name. Each has its adapter crate, such as
//! `cam-solidcam`, and `cam-adapters` lists them.
//!
//! Design goals: no UI or database code here; read as little as possible
//! (one pass over the file list, lazy reads, early stop on binary scans);
//! no per-line allocation when scanning G-code; projects are extracted in
//! parallel with rayon.

pub mod adapter;
pub mod extract;
pub mod fmt;
pub mod model;
pub mod patterns;
pub mod scan;
pub mod source;
pub mod text;
pub mod tool_kind;
