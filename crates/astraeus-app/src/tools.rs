//! Tool identities, grouping and descriptions shown in the tool strip and tooltips.

use eframe::egui;

use astraeus_core::{SplineKind, Tool};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ToolId {
    Sculpt(Tool),
    /// Grab / lift brush (F18): drag terrain with the cursor; Ctrl+drag lifts.
    Grab,
    /// Crater and impact tool (F33, Pro): click to place.
    Crater,
    /// Building pad (F82): click to place a flat rectangle.
    Pad,
    Ramp,
    Stamp,
    SelectRect,
    SelectBrush,
    Protect,
    /// Click-to-place spline of one kind (road, path, river, stream, ridge, valley, custom).
    Spline(SplineKind),
    Material,
    Objects,
    /// Spawn, town, checkpoint and landmark markers (F5, Pro).
    Marker,
    /// Walkable route check between two points (F8).
    Route,
    /// Path painter (F81): drag a footpath that flattens a strip and paints a material.
    PathPaint,
    /// Line of sight between two points (F91, Pro).
    Sight,
    /// Elevation profile along a line (F92).
    Profile,
    /// Biome painting (F61, Pro).
    Biome,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Sculpt,
    Select,
    Splines,
    Materials,
    Objects,
}

pub const ALL: [ToolId; 38] = [
    ToolId::Sculpt(Tool::RaiseLower),
    ToolId::Sculpt(Tool::Smooth),
    ToolId::Sculpt(Tool::Flatten),
    ToolId::Sculpt(Tool::Clay),
    ToolId::Sculpt(Tool::Scrape),
    ToolId::Sculpt(Tool::Terrace),
    ToolId::Sculpt(Tool::Noise),
    ToolId::Sculpt(Tool::Sharpen),
    ToolId::Sculpt(Tool::Erode),
    ToolId::Sculpt(Tool::Plateau),
    ToolId::Sculpt(Tool::Pinch),
    ToolId::Sculpt(Tool::Slope),
    ToolId::Sculpt(Tool::Dunes),
    ToolId::Sculpt(Tool::Rocks),
    ToolId::Sculpt(Tool::Hydro),
    ToolId::Grab,
    ToolId::Crater,
    ToolId::Pad,
    ToolId::Ramp,
    ToolId::Stamp,
    ToolId::SelectRect,
    ToolId::SelectBrush,
    ToolId::Protect,
    ToolId::Spline(SplineKind::Road),
    ToolId::Spline(SplineKind::Path),
    ToolId::Spline(SplineKind::River),
    ToolId::Spline(SplineKind::Stream),
    ToolId::Spline(SplineKind::Ridge),
    ToolId::Spline(SplineKind::Valley),
    ToolId::Spline(SplineKind::Custom),
    ToolId::Route,
    ToolId::Sight,
    ToolId::Profile,
    ToolId::PathPaint,
    ToolId::Material,
    ToolId::Biome,
    ToolId::Objects,
    ToolId::Marker,
];

/// The workflow tabs across the top of the window. Each tab owns a set of tools (possibly none) and its settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Workspace {
    Shape,
    Paint,
    Roads,
    Water,
    Plants,
    Objects,
    Export,
}

impl Workspace {
    pub const ALL: [Workspace; 7] = [Workspace::Shape, Workspace::Paint, Workspace::Roads, Workspace::Water, Workspace::Plants, Workspace::Objects, Workspace::Export];

    pub fn label(self) -> &'static str {
        match self {
            Workspace::Shape => "Shape",
            Workspace::Paint => "Paint",
            Workspace::Roads => "Roads & Rivers",
            Workspace::Water => "Water",
            Workspace::Plants => "Plants",
            Workspace::Objects => "Objects",
            Workspace::Export => "Export",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Workspace::Shape => "Sculpt, select and protect terrain",
            Workspace::Paint => "Paint Roblox materials",
            Workspace::Roads => "Roads, paths, rivers, streams, ridges and valleys",
            Workspace::Water => "Ocean, lakes and waterfalls",
            Workspace::Plants => "Vegetation layers and species",
            Workspace::Objects => "Roblox objects and supporting meshes",
            Workspace::Export => "Export files or a Worldforger world package",
        }
    }

    /// The tab a tool belongs to.
    pub fn of(t: ToolId) -> Workspace {
        match t {
            ToolId::Sculpt(_) | ToolId::Grab | ToolId::Crater | ToolId::Pad | ToolId::Ramp | ToolId::Stamp | ToolId::SelectRect | ToolId::SelectBrush | ToolId::Protect => Workspace::Shape,
            ToolId::Material | ToolId::Biome => Workspace::Paint,
            ToolId::Spline(_) | ToolId::Route | ToolId::Sight | ToolId::Profile | ToolId::PathPaint => Workspace::Roads,
            ToolId::Objects | ToolId::Marker => Workspace::Objects,
        }
    }

    /// Tools shown in this tab's tool list, in order. Empty for settings-only tabs (clicks in the view only navigate).
    pub fn tools(self) -> Vec<ToolId> {
        ALL.into_iter().filter(|t| Workspace::of(*t) == self).collect()
    }
}

impl ToolId {
    pub fn group(self) -> Group {
        match self {
            ToolId::Sculpt(_) | ToolId::Grab | ToolId::Crater | ToolId::Pad | ToolId::Ramp | ToolId::Stamp => Group::Sculpt,
            ToolId::SelectRect | ToolId::SelectBrush | ToolId::Protect => Group::Select,
            ToolId::Spline(_) | ToolId::Route | ToolId::Sight | ToolId::Profile | ToolId::PathPaint => Group::Splines,
            ToolId::Material | ToolId::Biome => Group::Materials,
            ToolId::Objects | ToolId::Marker => Group::Objects,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ToolId::Sculpt(t) => t.label(),
            ToolId::Grab => "Grab / Lift",
            ToolId::Crater => "Crater",
            ToolId::Pad => "Building pad",
            ToolId::Ramp => "Ramp",
            ToolId::Stamp => "Stamp",
            ToolId::SelectRect => "Shape select",
            ToolId::SelectBrush => "Brush select",
            ToolId::Protect => "Protection mask",
            ToolId::Spline(k) => k.label(),
            ToolId::Material => "Paint material",
            ToolId::Biome => "Paint biome",
            ToolId::Objects => "Objects",
            ToolId::Marker => "Markers",
            ToolId::Route => "Route check",
            ToolId::Sight => "Line of sight",
            ToolId::Profile => "Measure / profile",
            ToolId::PathPaint => "Path painter",
        }
    }

    /// Single-key shortcut (no modifiers).
    pub fn key(self) -> egui::Key {
        use egui::Key::*;
        match self {
            ToolId::Sculpt(Tool::RaiseLower) => Num1,
            ToolId::Sculpt(Tool::Smooth) => Num2,
            ToolId::Sculpt(Tool::Flatten) => Num3,
            ToolId::Sculpt(Tool::Clay) => Num4,
            ToolId::Sculpt(Tool::Scrape) => Num5,
            ToolId::Sculpt(Tool::Terrace) => Num6,
            ToolId::Sculpt(Tool::Noise) => Num7,
            ToolId::Sculpt(Tool::Sharpen) => S,
            ToolId::Sculpt(Tool::Erode) => D,
            ToolId::Sculpt(Tool::Plateau) => A,
            ToolId::Sculpt(Tool::Pinch) => F4,
            ToolId::Sculpt(Tool::Slope) => F5,
            ToolId::Sculpt(Tool::Dunes) => F7,
            ToolId::Sculpt(Tool::Rocks) => F8,
            ToolId::Sculpt(Tool::Hydro) => F9,
            ToolId::Grab => F3,
            ToolId::Crater => F6,
            ToolId::Pad => F12,
            ToolId::Ramp => Num8,
            ToolId::Stamp => Num9,
            ToolId::SelectRect => X,
            ToolId::SelectBrush => B,
            ToolId::Protect => P,
            ToolId::Spline(SplineKind::Road) => R,
            ToolId::Spline(SplineKind::River) => V,
            ToolId::Spline(SplineKind::Stream) => Num0,
            ToolId::Spline(SplineKind::Path) => N,
            ToolId::Spline(SplineKind::Ridge) => E,
            ToolId::Spline(SplineKind::Valley) => Y,
            ToolId::Spline(SplineKind::Custom) => C,
            ToolId::Material => M,
            ToolId::Biome => F10,
            ToolId::Objects => Q,
            ToolId::Marker => K,
            ToolId::Route => F2,
            ToolId::Sight => Z,
            ToolId::Profile => Semicolon,
            ToolId::PathPaint => F11,
        }
    }

    pub fn key_label(self) -> String {
        self.key().name().to_string()
    }

    /// Operation, modifiers and what it changes.
    pub fn help(self) -> &'static str {
        match self {
            ToolId::Sculpt(Tool::RaiseLower) => "Raise terrain under the brush (studs per second).\nCtrl: lower · Shift: smooth\nWrites to the active layer.",
            ToolId::Sculpt(Tool::Smooth) => "Relax toward the local average (passes per second).\nWrites to the active layer.",
            ToolId::Sculpt(Tool::Flatten) => "Pull toward a target elevation (share of the gap per second).\nCtrl+click: sample target · Shift: smooth\nWrites to the active layer.",
            ToolId::Sculpt(Tool::Clay) => "Build up toward a plane just above the local mean.\nCtrl: dig · Shift: smooth\nWrites to the active layer.",
            ToolId::Sculpt(Tool::Scrape) => "Shave peaks down to the local mean plane.\nCtrl: fill hollows · Shift: smooth\nWrites to the active layer.",
            ToolId::Sculpt(Tool::Terrace) => "Pull heights toward stepped terraces.\nShift: smooth\nWrites to the active layer.",
            ToolId::Sculpt(Tool::Noise) => "Add seeded fractal detail (studs per second).\nCtrl: invert · Shift: smooth\nWrites to the active layer.",
            ToolId::Sculpt(Tool::Sharpen) => "Exaggerate detail away from the local average: crisper ridges, deeper creases (passes per second).
Shift: smooth
Writes to the active layer.",
            ToolId::Sculpt(Tool::Erode) => "Let steep slopes slump into scree: material slides downhill until no step is steeper than the talus angle.
Moves material, never adds it · Shift: smooth
Writes to the active layer.",
            ToolId::Sculpt(Tool::Plateau) => "Raise low ground up to a level, never cutting anything above it: mesas, shelves and building pads.
Ctrl: carve down to the level instead · Shift: smooth
Target is shared with Flatten. Writes to the active layer.",
            ToolId::Sculpt(Tool::Hydro) => "Paint water erosion (Pro): rain droplets run downhill under the brush, carving gullies and leaving sediment lower down.\nShift: smooth · the Noise seed varies the pattern\nWrites to the active layer.",
            ToolId::Sculpt(Tool::Rocks) => "Scatter rounded boulders under the brush (rocks per second, largest size). Each boulder is at most half its diameter tall.\nCtrl: press pits instead · Shift: smooth · the Noise seed varies the pattern\nWrites to the active layer.",
            ToolId::Sculpt(Tool::Dunes) => "Paint wind dunes (Pro): crests across the wind, a gentle windward slope and a steep lee side.\nSet spacing and wind direction in the settings · Ctrl: erode the pattern · Shift: smooth\nWrites to the active layer.",
            ToolId::Sculpt(Tool::Slope) => "Shape a slope at the target angle: the plane goes through the point where you start the stroke and falls along the ground's downhill direction there.\nCtrl: slope upward instead · Shift: smooth\nWrites to the active layer.",
            ToolId::Sculpt(Tool::Pinch) => "Pull the terrain toward the brush centre: ridges and creases you stroke along become narrower and sharper.\nCtrl: raise a sharp ridge along the stroke (at the Raise rate) · Shift: smooth\nWrites to the active layer.",
            ToolId::Crater => "Click to place an impact crater: a bowl below the ground at the click, a raised rim and rough ejecta (radius = brush radius).\nEach click is one undo step and gets a new random pattern. Writes to the active layer.",
            ToolId::Pad => "Click to place a flat building pad at the ground height under the cursor (width, length, rotation and soft edges in the settings).\nCtrl+click: use the Flatten elevation instead · each click is one undo step. Writes to the active layer; selection and protection limit it.",
            ToolId::Grab => "Drag to pull the terrain under the brush along with the cursor.\nCtrl+drag: lift (up) or lower (down) it · Esc cancels · one undo step per drag.\nUses the brush radius and falloff. Writes to the active layer.",
            ToolId::Ramp => "Click start, click end, then Enter or Apply.\nBuilds a straight ramp between two elevations.\nEsc cancels. Writes to the active layer.",
            ToolId::Stamp => "Click to place a height stamp (radius, rotation, intensity).\nCtrl: subtract · , and . rotate by 15°\nWrites to the active layer.",
            ToolId::SelectRect => "Select terrain with a rectangle, ellipse, lasso or polygon (choose in the settings).\nShift: add · Ctrl: subtract · Shift+Ctrl: intersect · soft edge from Feather.\nSelections limit sculpting and procedural operations.",
            ToolId::SelectBrush => "Paint the selection. Ctrl: erase.\nSelections limit sculpting and procedural operations.",
            ToolId::Protect => "Paint protection (soft edge from the brush falloff). Ctrl: erase · Invert and Clear in the settings.\nProtected terrain is never changed by sculpting, stamps, ramps, splines, procedural operations or material painting.",
            ToolId::Spline(SplineKind::Road) => "Click to add road points · Enter or double-click finishes · Esc cancels a spline in progress.\nDrag points to move; click the curve to insert a point; Delete removes the selected point.\nRoads grade the terrain to their elevation profile. Splines stay editable until baked.",
            ToolId::Spline(SplineKind::Path) => "Click to add path points · Enter or double-click finishes · Esc cancels a spline in progress.\nDrag points to move; click the curve to insert a point; Delete removes the selected point.\nPaths are narrow roads that grade the terrain. Splines stay editable until baked.",
            ToolId::Spline(SplineKind::River) => "Click to add river points (upstream first) · Enter or double-click finishes · Esc cancels.\nDrag points to move; click the curve to insert a point.\nPoint elevation = water surface. Rivers only carve and are never closed; WorldForger fills their water.",
            ToolId::Spline(SplineKind::Stream) => "Click to add stream points (upstream first) · Enter or double-click finishes · Esc cancels.
Drag points to move; click the curve to insert a point.
A narrow river (own component type): carves a bed with a bank and fills water in Roblox.",
            ToolId::Spline(SplineKind::Ridge) => "Click to add ridge points · Enter or double-click finishes · Esc cancels.\nDrag points to move; click the curve to insert a point.\nRidges raise the terrain by Height along the curve. Splines stay editable until baked.",
            ToolId::Spline(SplineKind::Valley) => "Click to add valley points · Enter or double-click finishes · Esc cancels.\nDrag points to move; click the curve to insert a point.\nValleys lower the terrain by Depth along the curve. Splines stay editable until baked.",
            ToolId::Spline(SplineKind::Custom) => "Click to add points · Enter or double-click finishes · Esc cancels.\nDrag points to move; click the curve to insert a point.\nRaise, lower or flatten to the profile, chosen in Mode. Splines stay editable until baked.",
            ToolId::Material => "Paint a Roblox material (hard edged). Ctrl: erase override.\nI: sample the material under the cursor.",
            ToolId::Biome => "Paint a biome (Pro): inside it the biome's material rules and plant layers apply. Other biomes give way under the brush.\nCtrl: erase · the first stroke of a biome adds its rules and plant layers (editable).",
            ToolId::Objects => "Click a mesh to select it; drag to move it over the terrain.\nDelete removes it. Meshes never change heights.",
            ToolId::PathPaint => "Drag to paint a footpath: on release the strip under the stroke is flattened across (following the ground along it, smoothed) and painted with the chosen material.\nWidth and softness in the settings · Esc cancels · one undo step per path. Writes to the active layer; selection and protection limit it.",
            ToolId::Profile => "Measure in studs: click a start point, then an end point. Shows the horizontal and 3D distance, height difference and average slope, and the elevation profile along the line (climb, descent, steepest grade).\nRead only.",
            ToolId::Sight => "Line of sight (Pro): click where the viewer stands, then the target.\nShows whether the target is visible from the eye height and where the terrain blocks the view. Read only.",
            ToolId::Route => "Click a start point, then an end point: shows whether a walkable route exists under the slope limit, and draws it.\nRead only: the terrain is never changed.",
            ToolId::Marker => "Click the terrain to place a spawn, town, checkpoint or landmark marker; click a marker to select it.\nDelete removes it. Markers never change terrain; the Astraeus Link plugin creates them as parts.",
        }
    }
}
