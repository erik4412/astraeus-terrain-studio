//! Project persistence, Roblox export and mesh import. No UI dependencies.
//!
//! The project format (`.astraeus`) is Astraeus's own editing format and is
//! deliberately separate from any future Worldforger interchange package.

pub mod batch;
pub mod checks;
pub mod export;
pub mod decode;
pub mod engines;
pub mod format;
pub mod import;
pub mod luau;
pub mod obj;
pub mod project;
pub mod share;
pub mod wfg;
// [wave2:B] begin
pub mod wfg_vegetation;
// [wave2:B] end

pub use export::{ExportContext, ExportReport, ExportSettings, Resolution};
pub use format::ProjectError;
pub use project::{decode_document, encode_document, load_document, save_document};
