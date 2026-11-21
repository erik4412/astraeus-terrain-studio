//! Project persistence and heightmap export. No UI dependencies.
//!
//! The project format (`.astraeus`) is Astraeus's own editing format. It is
//! deliberately separate from the future Worldforger interchange package.

pub mod export;
pub mod format;

pub use export::{ExportReport, ExportSettings, analyze_export, export_heightmap};
pub use format::{ProjectError, decode_project, encode_project, load_project, save_project};
