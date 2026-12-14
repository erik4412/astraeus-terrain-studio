//! Astraeus terrain core: authoritative height data, the layered document,
//! brushes, strokes, splines, masks, materials, procedural operations and
//! history. No window, UI or GPU dependencies.

pub mod analysis;
pub mod biomes;
pub mod brush;
pub mod coast;
pub mod critique;
pub mod document;
pub mod erosion;
pub mod heightfield;
pub mod history;
pub mod limits;
pub mod markers;
pub mod material;
pub mod noise;
pub mod objects;
pub mod ops;
pub mod presets;
pub mod route;
pub mod spline;
pub mod stamp;
pub mod stroke;
pub mod templates;
pub mod tiles;
pub mod transform;
// [wave2:B] begin vegetation module
pub mod vegetation;
// [wave2:B] end
pub mod water;

pub use brush::{BrushSettings, DabOp, Falloff, FlattenTarget, Tool};
pub use document::{BlendMode, Document, EditError, Layer, LayerSource, MaskCombine, MeshObject};
pub use heightfield::{Heightfield, Rect, TerrainError, TerrainSpec};
pub use history::History;
pub use limits::{Edition, Feature, Locked};
pub use material::{Material, MaterialRule, RuleMask};
pub use spline::{ControlPoint, Spline, SplineKind};
pub use stroke::{PaintTarget, Stroke, StrokeKind};
pub use tiles::TiledRaster;
