//! Free and Pro editions: every Free limit and Pro feature lives here, so the
//! numbers are easy to change. The app runs as Free and marks Pro features as Pro only;
//! Pro (everything unlocked, the normal engine caps such as 4096 samples still apply) is the
//! Pro build (`astraeus-app --features pro`) and the scripted self-test.
//!
//! The checks run in the code that does the work (adding layers and splines,
//! erosion, imports, exports). Loading and saving never check: a project over
//! the Free limits opens and saves unchanged, it just cannot grow or export.

use crate::document::Document;
use crate::ops::OperationSpec;

/// Largest terrain (samples per axis) Free can create, import or export.
pub const FREE_MAX_SAMPLES_PER_AXIS: u32 = 512;
/// Layers a Free project may have.
pub const FREE_MAX_LAYERS: usize = 3;
/// Splines (roads, rivers, paths, streams, ridges, valleys) a Free project may have.
pub const FREE_MAX_SPLINES: usize = 1;
/// Thermal erosion iterations Free may run in one pass (Pro: the dialog's 2000).
pub const FREE_MAX_THERMAL_ITERATIONS: u32 = 30;
/// Hydraulic erosion is Pro only.
pub const FREE_HYDRAULIC_EROSION: bool = false;
/// Worldforger world package (.wfgworld) export is Pro only.
pub const FREE_WORLDFORGER_EXPORT: bool = false;
/// Tiled Link export (F4) is Pro only.
pub const FREE_TILED_EXPORT: bool = false;
/// Gameplay markers (F5) are Pro only.
pub const FREE_MARKERS: bool = false;
/// Scatter placement points in the Link package (F6) are Pro only.
pub const FREE_SCATTER_EXPORT: bool = false;
/// Move / rotate / scale the selected terrain (F25) is Pro only.
pub const FREE_SELECTION_TRANSFORM: bool = false;
/// Pro stamp library (F12): Mountain/Volcano stamps, shape blends, saved user stamps. Dome/Mesa/Crater/Ridge and
/// loading a PNG for the session stay Free.
pub const FREE_STAMP_LIBRARY: bool = false;
/// Crater and impact tool (F33) is Pro only.
pub const FREE_CRATER_TOOL: bool = false;
/// Dune brush (F34) is Pro only.
pub const FREE_DUNE_BRUSH: bool = false;
/// Cut and fill volumes with heat overlay (F36) are Pro only.
pub const FREE_CUT_FILL: bool = false;
/// Warp (noise distortion of a selection, F37) is Pro only.
pub const FREE_WARP: bool = false;
/// Heightmap blend modes (max / min / average) and selection masking on layer import (F38) are Pro only.
/// Add and Set (the existing layer import) stay Free.
pub const FREE_HEIGHTMAP_BLEND: bool = false;
/// Tide preview slider (F45) is Pro only.
pub const FREE_TIDE_PREVIEW: bool = false;
/// Flow and sediment maps as masks (F52) are Pro only.
pub const FREE_FLOW_MAPS: bool = false;
/// Seed gallery (F53) and Randomise with locks (F55) in the noise dialog are Pro only. Tileable noise (F54) is Free.
pub const FREE_NOISE_EXPLORE: bool = false;
/// Biome painting (F61) is Pro only.
pub const FREE_BIOMES: bool = false;
/// Custom material slots (F65) are Pro only.
pub const FREE_MATERIAL_SLOTS: bool = false;
/// Material texture sets (F67: colour, normal, roughness asset ids) are Pro only.
pub const FREE_MATERIAL_TEXTURES: bool = false;
/// Material presets (F69: Autumn, Volcanic, Arctic and shared .astmatset files) are Pro only.
pub const FREE_MATERIAL_PRESETS: bool = false;
/// Snow line and tree line (F72) are Pro only.
pub const FREE_ALTITUDE_LINES: bool = false;
/// The stylise filter (F74: low-poly, terraced, smooth) is Pro only.
pub const FREE_STYLISE: bool = false;
/// Coastline shaping (F41), river meanders (F42) and the waterfall detector (F43) are Pro only.
pub const FREE_COAST_TOOLS: bool = false;
/// Road auto-flatten and banking on curves (F80) are Pro only; the grade and bend warnings stay Free.
pub const FREE_ROAD_TOOLS: bool = false;
/// The hillside terrace generator (F83) is Pro only.
pub const FREE_TERRACE_GENERATOR: bool = false;
/// The line-of-sight tool (F91) is Pro only.
pub const FREE_LINE_OF_SIGHT: bool = false;
/// The Roblox performance estimate (F94) is Pro only.
pub const FREE_PERF_ESTIMATE: bool = false;
/// Auto-fix for spikes, pits and edges (F95) is Pro only.
pub const FREE_AUTO_FIX: bool = false;
/// Automatic plant clearings along roads, paths and pads (F101) are Pro only.
pub const FREE_AUTO_CLEARINGS: bool = false;
/// Shareable prop set files (F102, `.astprops`) are Pro only.
pub const FREE_PROP_SETS: bool = false;
/// The screenshot and timelapse recorder (F114) and the flythrough camera path (F119) are Pro only.
pub const FREE_RECORDER: bool = false;
/// Crop and stitch maps (F122) are Pro only.
pub const FREE_CROP_STITCH: bool = false;
/// Batch export of several projects (F123) is Pro only.
pub const FREE_BATCH_EXPORT: bool = false;
/// The reference image overlay (F125) is Pro only.
pub const FREE_REFERENCE_IMAGE: bool = false;
/// Importing a Blender OBJ as terrain heights (F128) is Pro only.
pub const FREE_OBJ_TERRAIN: bool = false;
/// Export for Unity, Unreal, Godot and OBJ (F129) is Pro only.
pub const FREE_ENGINE_EXPORT: bool = false;
/// Added to the standard export's metadata in Free. The terrain data itself is never marked.
pub const FREE_METADATA_LINE: &str = "Made with Astraeus Terrain Studio (Free)";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Edition {
    #[default]
    Free,
    Pro,
}

/// A Pro feature, as the "Pro only" notice names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Feature {
    LargeTerrain,
    MoreLayers,
    MoreSplines,
    HydraulicErosion,
    LongThermalErosion,
    WorldforgerExport,
    TiledExport,
    Markers,
    ScatterExport,
    SelectionTransform,
    StampLibrary,
    CraterTool,
    DuneBrush,
    CutFill,
    Warp,
    HeightmapBlend,
    TidePreview,
    FlowMaps,
    NoiseExplore,
    Biomes,
    MaterialSlots,
    MaterialTextures,
    MaterialPresets,
    AltitudeLines,
    Stylise,
    /// F41–F43: coastline, meanders, waterfall detection.
    WaterTools,
    /// F80: road auto-flatten and banking.
    RoadTools,
    /// F83: hillside terrace generator.
    TerraceGenerator,
    /// F91: line-of-sight tool.
    LineOfSight,
    /// F94: Roblox performance estimate.
    PerfEstimate,
    /// F95: auto-fix spikes, pits and edges.
    AutoFix,
    /// F101: automatic plant clearings.
    AutoClearings,
    /// F102: shareable prop set files.
    PropSets,
    /// F114: screenshot and timelapse recorder.
    Recorder,
    /// F122: crop and stitch maps.
    CropStitch,
    /// F123: batch export.
    BatchExport,
    /// F125: reference image overlay.
    ReferenceImage,
    /// F128: OBJ mesh as terrain heights.
    ObjTerrain,
    /// F129: export for other engines.
    EngineExport,
}

impl Feature {
    /// Whether Free includes this on/off feature (the `FREE_*` flags). Counted limits (size, layers,
    /// splines, thermal iterations) are checked by their own functions and are never "free" here.
    pub fn free(self) -> bool {
        match self {
            Feature::HydraulicErosion => FREE_HYDRAULIC_EROSION,
            Feature::WorldforgerExport => FREE_WORLDFORGER_EXPORT,
            Feature::TiledExport => FREE_TILED_EXPORT,
            Feature::Markers => FREE_MARKERS,
            Feature::ScatterExport => FREE_SCATTER_EXPORT,
            Feature::SelectionTransform => FREE_SELECTION_TRANSFORM,
            Feature::StampLibrary => FREE_STAMP_LIBRARY,
            Feature::CraterTool => FREE_CRATER_TOOL,
            Feature::DuneBrush => FREE_DUNE_BRUSH,
            Feature::CutFill => FREE_CUT_FILL,
            Feature::Warp => FREE_WARP,
            Feature::HeightmapBlend => FREE_HEIGHTMAP_BLEND,
            Feature::TidePreview => FREE_TIDE_PREVIEW,
            Feature::FlowMaps => FREE_FLOW_MAPS,
            Feature::NoiseExplore => FREE_NOISE_EXPLORE,
            Feature::Biomes => FREE_BIOMES,
            Feature::MaterialSlots => FREE_MATERIAL_SLOTS,
            Feature::MaterialTextures => FREE_MATERIAL_TEXTURES,
            Feature::MaterialPresets => FREE_MATERIAL_PRESETS,
            Feature::AltitudeLines => FREE_ALTITUDE_LINES,
            Feature::Stylise => FREE_STYLISE,
            Feature::WaterTools => FREE_COAST_TOOLS,
            Feature::RoadTools => FREE_ROAD_TOOLS,
            Feature::TerraceGenerator => FREE_TERRACE_GENERATOR,
            Feature::LineOfSight => FREE_LINE_OF_SIGHT,
            Feature::PerfEstimate => FREE_PERF_ESTIMATE,
            Feature::AutoFix => FREE_AUTO_FIX,
            Feature::AutoClearings => FREE_AUTO_CLEARINGS,
            Feature::PropSets => FREE_PROP_SETS,
            Feature::Recorder => FREE_RECORDER,
            Feature::CropStitch => FREE_CROP_STITCH,
            Feature::BatchExport => FREE_BATCH_EXPORT,
            Feature::ReferenceImage => FREE_REFERENCE_IMAGE,
            Feature::ObjTerrain => FREE_OBJ_TERRAIN,
            Feature::EngineExport => FREE_ENGINE_EXPORT,
            Feature::LargeTerrain | Feature::MoreLayers | Feature::MoreSplines | Feature::LongThermalErosion => false,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Feature::LargeTerrain => "Large terrains",
            Feature::MoreLayers => "Unlimited layers",
            Feature::MoreSplines => "Unlimited roads and rivers",
            Feature::HydraulicErosion => "Hydraulic erosion",
            Feature::LongThermalErosion => "Long thermal erosion runs",
            Feature::WorldforgerExport => "Worldforger world package export",
            Feature::TiledExport => "Tiled world export",
            Feature::Markers => "Spawn, town, checkpoint and landmark markers",
            Feature::ScatterExport => "Scatter placement export",
            Feature::SelectionTransform => "Selection transform",
            Feature::StampLibrary => "Stamp library",
            Feature::CraterTool => "Crater and impact tool",
            Feature::DuneBrush => "Dune brush",
            Feature::CutFill => "Cut and fill volumes",
            Feature::Warp => "Warp selection",
            Feature::HeightmapBlend => "Heightmap blend modes",
            Feature::TidePreview => "Tide preview",
            Feature::FlowMaps => "Flow and sediment maps",
            Feature::NoiseExplore => "Seed gallery and Randomise",
            Feature::Biomes => "Biome painting",
            Feature::MaterialSlots => "Custom material slots",
            Feature::MaterialTextures => "Material texture sets",
            Feature::MaterialPresets => "Material presets",
            Feature::AltitudeLines => "Snow line and tree line",
            Feature::Stylise => "Stylise filter",
            Feature::WaterTools => "Coastline, meander and waterfall tools",
            Feature::RoadTools => "Road auto-flatten and banking",
            Feature::TerraceGenerator => "Terrace generator",
            Feature::LineOfSight => "Line of sight",
            Feature::PerfEstimate => "Roblox performance estimate",
            Feature::AutoFix => "Auto-fix spikes, pits and edges",
            Feature::AutoClearings => "Automatic clearings",
            Feature::PropSets => "Prop set files",
            Feature::Recorder => "Screenshot and timelapse recorder",
            Feature::CropStitch => "Crop and stitch maps",
            Feature::BatchExport => "Batch export",
            Feature::ReferenceImage => "Reference image overlay",
            Feature::ObjTerrain => "Blender OBJ as terrain",
            Feature::EngineExport => "Export for Unity, Unreal, Godot and OBJ",
        }
    }

    pub fn description(self) -> String {
        match self {
            Feature::LargeTerrain => format!(
                "Create, import and export terrains above {0} × {0} samples, up to Roblox's 4096 × 4096 heightmap limit.",
                FREE_MAX_SAMPLES_PER_AXIS
            ),
            Feature::MoreLayers => format!("Stack more than {FREE_MAX_LAYERS} layers (sculpt, noise, erosion and imported heightmaps) in one project."),
            Feature::MoreSplines => format!("Add more than {FREE_MAX_SPLINES} spline (roads, rivers, paths, streams, ridges and valleys) per project."),
            Feature::HydraulicErosion => "Carve realistic water-worn channels and sediment fans with droplet-based hydraulic erosion.".into(),
            Feature::LongThermalErosion => format!("Run thermal erosion for more than {FREE_MAX_THERMAL_ITERATIONS} iterations per pass, for fully settled talus slopes."),
            Feature::WorldforgerExport => {
                "Export one .wfgworld package with terrain, paint, water, roads, rivers, objects and plants for the Worldforger plugin.".into()
            }
            Feature::Biomes => "Paint forest, meadow, alpine, wetland and desert regions; each brings its own materials and plants.".into(),
            Feature::MaterialSlots => "Name your own materials (base Roblox material and colour) and use them in the painter and rules.".into(),
            Feature::MaterialTextures => "Give a custom material colour, normal and roughness maps from Roblox assets you uploaded.".into(),
            Feature::MaterialPresets => "Turn a world autumnal, volcanic or arctic in one click by swapping several materials, and share your own presets.".into(),
            Feature::AltitudeLines => "Snow above a ragged snow line on gentle slopes, and trees that stop at a tree line.".into(),
            Feature::Stylise => "Give the terrain a low-poly, terraced or smooth look in one step.".into(),
            Feature::NoiseExplore => "Compare nine noise seeds side by side, and randomise the parameters you have not locked.".into(),
            Feature::FlowMaps => "Turn where water flows and where erosion left sediment into masks for painting, plants and selections.".into(),
            Feature::TidePreview => "Preview the sea at high and low tide without changing the terrain.".into(),
            Feature::EngineExport => "Take your terrain to Unity, Unreal Engine or Godot, or out as an OBJ mesh.".into(),
            Feature::ObjTerrain => "Turn a terrain mesh from Blender (OBJ) into an editable height layer.".into(),
            Feature::ReferenceImage => "Drape a map or sketch over the terrain to trace roads, rivers and coastlines.".into(),
            Feature::BatchExport => "Export the heightmap, colormap and Link package of many projects in one go.".into(),
            Feature::CropStitch => "Crop the map to the selection, or join another project's terrain onto any side.".into(),
            Feature::Recorder => "Save clean images of the 3D view with a transparent or custom background, and record timelapses as image sequences.".into(),
            Feature::PropSets => "Save plant and prop layers, with their Roblox models and rules, as a file to share and load into other projects.".into(),
            Feature::AutoClearings => "Keep every plant layer clear of roads, paths, building pads and painted paths in one click.".into(),
            Feature::AutoFix => "Find single-sample spikes and pits and jagged borders, preview the fix and accept it in one step.".into(),
            Feature::PerfEstimate => "Estimate voxels, parts and plant triangles in Roblox, with a rating and tips before you import.".into(),
            Feature::LineOfSight => "Check what a player standing at one point can see at another, and where the view is blocked.".into(),
            Feature::TerraceGenerator => "Cut hillsides into flat building terraces with retaining banks, leaving flat ground alone.".into(),
            Feature::RoadTools => "Fit a road's elevations to the terrain within its maximum grade in one click, and bank it on curves.".into(),
            Feature::WaterTools => "Shape beaches, shallows and sea cliffs, give rivers natural meanders, and find waterfalls along them automatically.".into(),
            Feature::HeightmapBlend => "Blend an imported heightmap by raising to it, lowering to it or averaging, and only inside the selection.".into(),
            Feature::Warp => "Twist the selected terrain sideways with smooth noise for natural, swirling shapes.".into(),
            Feature::CutFill => "See how much ground you removed and added against a reference, with a red/blue heat overlay.".into(),
            Feature::DuneBrush => "Paint wind-shaped dunes with a gentle windward slope and a steep lee side, at the spacing and wind direction you choose.".into(),
            Feature::CraterTool => "Click to blast impact craters with a bowl, a raised rim and rough ejecta.".into(),
            Feature::StampLibrary => "Mountain and volcano stamps, raise-to / lower-to shape blending, and your own stamps kept in a library between sessions.".into(),
            Feature::SelectionTransform => "Move, rotate and scale the selected terrain with soft, blended borders.".into(),
            Feature::ScatterExport => "Export every plant and prop placement (position, rotation, scale, category); the Astraeus Link plugin clones the model you pick per category.".into(),
            Feature::Markers => "Place named spawn points, towns, checkpoints and landmarks; the Astraeus Link plugin creates them as parts in an AstraeusMarkers folder.".into(),
            Feature::TiledExport => "Split a large world into a grid of Link package tiles with matching edges, imported in order by the Astraeus Link plugin.".into(),
        }
    }
}

/// The action needs Pro.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Locked(pub Feature);

impl std::fmt::Display for Locked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} needs Astraeus Terrain Studio Pro.", self.0.name())
    }
}

impl std::error::Error for Locked {}

fn gate(allowed: bool, feature: Feature) -> Result<(), Locked> {
    if allowed { Ok(()) } else { Err(Locked(feature)) }
}

impl Edition {
    pub fn is_pro(self) -> bool {
        self == Edition::Pro
    }

    pub fn label(self) -> &'static str {
        match self {
            Edition::Free => "Free",
            Edition::Pro => "Pro",
        }
    }

    /// Terrain of `columns × rows` samples (new, imported or exported).
    pub fn check_size(self, columns: u32, rows: u32) -> Result<(), Locked> {
        gate(self.is_pro() || columns.max(rows) <= FREE_MAX_SAMPLES_PER_AXIS, Feature::LargeTerrain)
    }

    /// A project that would have `count` layers after the change.
    pub fn check_layers(self, count: usize) -> Result<(), Locked> {
        gate(self.is_pro() || count <= FREE_MAX_LAYERS, Feature::MoreLayers)
    }

    /// A project that would have `count` splines after the change.
    pub fn check_splines(self, count: usize) -> Result<(), Locked> {
        gate(self.is_pro() || count <= FREE_MAX_SPLINES, Feature::MoreSplines)
    }

    pub fn check_operation(self, op: &OperationSpec) -> Result<(), Locked> {
        match op {
            OperationSpec::Noise { .. } => Ok(()),
            OperationSpec::Thermal { params, .. } => {
                gate(self.is_pro() || params.iterations <= FREE_MAX_THERMAL_ITERATIONS, Feature::LongThermalErosion)
            }
            OperationSpec::Hydraulic { .. } => gate(self.is_pro() || FREE_HYDRAULIC_EROSION, Feature::HydraulicErosion),
        }
    }

    pub fn check_worldforger_export(self) -> Result<(), Locked> {
        self.check_feature(Feature::WorldforgerExport)
    }

    /// An on/off feature: Pro, or Free when its `FREE_*` flag allows it.
    pub fn check_feature(self, f: Feature) -> Result<(), Locked> {
        gate(self.is_pro() || f.free(), f)
    }

    /// Every export: the project as it is must fit the edition (size, layers, splines).
    pub fn check_project(self, columns: u32, rows: u32, layers: usize, splines: usize) -> Result<(), Locked> {
        self.check_size(columns, rows)?;
        self.check_layers(layers)?;
        self.check_splines(splines)
    }

    /// Exports: the document as it is must fit the edition, including Pro-only content it already holds.
    pub fn check_document(self, doc: &Document) -> Result<(), Locked> {
        self.check_project(doc.spec.columns, doc.spec.rows, doc.layers.len(), doc.splines.len())?;
        if doc.markers.is_empty() { Ok(()) } else { self.check_feature(Feature::Markers) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::erosion::{HydraulicParams, ThermalParams};
    use crate::heightfield::{Heightfield, TerrainSpec};
    use crate::ops::Scope;
    use crate::spline::{ControlPoint, Spline, SplineKind};
    use crate::{Document, LayerSource};

    fn doc(samples: u32) -> Document {
        let s = TerrainSpec::from_footprint(samples as f32 * 4.0, samples as f32 * 4.0, 4.0).unwrap();
        Document::from_base(&Heightfield::flat(s, 0.0).unwrap())
    }

    #[test]
    fn free_rejects_and_pro_allows() {
        use Edition::{Free, Pro};
        assert_eq!(Free.check_size(512, 512), Ok(()));
        assert_eq!(Free.check_size(513, 512), Err(Locked(Feature::LargeTerrain)));
        assert_eq!(Free.check_size(512, 513), Err(Locked(Feature::LargeTerrain)));
        assert_eq!(Pro.check_size(4096, 4096), Ok(()));
        assert_eq!(Free.check_layers(3), Ok(()));
        assert_eq!(Free.check_layers(4), Err(Locked(Feature::MoreLayers)));
        assert_eq!(Pro.check_layers(40), Ok(()));
        assert_eq!(Free.check_splines(1), Ok(()));
        assert_eq!(Free.check_splines(2), Err(Locked(Feature::MoreSplines)));
        assert_eq!(Pro.check_splines(2), Ok(()));
        let hydro = OperationSpec::Hydraulic { params: HydraulicParams::default(), scope: Scope::WholeTerrain };
        assert_eq!(Free.check_operation(&hydro), Err(Locked(Feature::HydraulicErosion)));
        assert_eq!(Pro.check_operation(&hydro), Ok(()));
        let thermal = |iterations| OperationSpec::Thermal { params: ThermalParams { iterations, ..Default::default() }, scope: Scope::WholeTerrain };
        assert_eq!(Free.check_operation(&thermal(FREE_MAX_THERMAL_ITERATIONS)), Ok(()));
        assert_eq!(Free.check_operation(&thermal(FREE_MAX_THERMAL_ITERATIONS + 1)), Err(Locked(Feature::LongThermalErosion)));
        assert_eq!(Pro.check_operation(&thermal(2000)), Ok(()));
        assert_eq!(Free.check_worldforger_export(), Err(Locked(Feature::WorldforgerExport)));
        assert_eq!(Pro.check_worldforger_export(), Ok(()));
        assert_eq!(Free.check_feature(Feature::TiledExport), Err(Locked(Feature::TiledExport)));
        assert_eq!(Pro.check_feature(Feature::TiledExport), Ok(()));
    }

    #[test]
    fn document_actions_are_gated_and_leave_the_document_unchanged() {
        let mut d = doc(64);
        d.add_user_layer(Edition::Free, "Two", LayerSource::Sculpt, None).unwrap();
        d.add_user_layer(Edition::Free, "Three", LayerSource::Sculpt, None).unwrap();
        let ids: Vec<u64> = d.layers.iter().map(|l| l.id).collect();
        let next = d.next_id;
        assert_eq!(d.add_user_layer(Edition::Free, "Four", LayerSource::Sculpt, None), Err(Locked(Feature::MoreLayers)));
        assert_eq!(d.layers.iter().map(|l| l.id).collect::<Vec<_>>(), ids, "a refused layer is not added");
        assert_eq!(d.next_id, next, "a refused layer allocates no id");
        assert!(d.add_user_layer(Edition::Pro, "Four", LayerSource::Sculpt, None).is_ok());

        let road = |id| Spline::new(id, SplineKind::Road, "Road", ControlPoint::new(0.0, 0.0, 0.0));
        d.add_spline(Edition::Free, road(100)).unwrap();
        assert_eq!(d.add_spline(Edition::Free, road(101)), Err(Locked(Feature::MoreSplines)));
        assert_eq!(d.splines.len(), 1);
        d.add_spline(Edition::Pro, road(101)).unwrap();
        assert_eq!(d.splines.len(), 2);
    }

    #[test]
    fn over_limit_project_blocks_growth_and_export_but_allows_shrinking() {
        let mut d = doc(600);
        for n in 0..4 {
            d.add_user_layer(Edition::Pro, &format!("L{n}"), LayerSource::Sculpt, None).unwrap();
        }
        assert_eq!(Edition::Free.check_document(&d), Err(Locked(Feature::LargeTerrain)));
        assert_eq!(Edition::Pro.check_document(&d), Ok(()));
        assert!(d.add_user_layer(Edition::Free, "More", LayerSource::Sculpt, None).is_err());
        assert_eq!(d.layers.len(), 5, "nothing removed to fit the limit");
        // Removing a layer is never limited.
        d.layers.pop();
        assert_eq!(d.layers.len(), 4);
        // Markers are Pro content: a small Free project holding one cannot export until it is removed.
        let mut d = doc(64);
        d.markers.push(crate::markers::Marker::new(1, crate::markers::MarkerKind::Spawn, "Spawn 1", [0.0; 3]));
        assert_eq!(Edition::Free.check_document(&d), Err(Locked(Feature::Markers)));
        assert_eq!(Edition::Pro.check_document(&d), Ok(()));
    }
}
