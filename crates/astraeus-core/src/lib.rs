//! Astraeus terrain core: authoritative height data, brushes, strokes, history
//! and dirty regions. No window, UI or GPU dependencies.
//!
//! Extension boundaries (future, not implemented):
//! - Layers and masks: a compositor that owns several rasters and produces the
//!   [`Heightfield`]; commands keep reducing to [`history::Edit`].
//! - Splines, stamps, erosion and AI: commands that produce an `Edit` (or a
//!   layer) so every result is inspectable and undoable.
//! - Materials: a parallel raster with the same [`TerrainSpec`].

pub mod brush;
pub mod heightfield;
pub mod history;
pub mod stroke;

pub use brush::{BrushSettings, DabOp, Falloff, FlattenTarget, Tool};
pub use heightfield::{Heightfield, Rect, TerrainError, TerrainSpec};
pub use history::{Edit, History};
pub use stroke::Stroke;
