//! Tool identities, grouping and descriptions shown in the tool strip and tooltips.

use eframe::egui;

use astraeus_core::{SplineKind, Tool};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ToolId {
    Sculpt(Tool),
    Ramp,
    Stamp,
    SelectRect,
    SelectBrush,
    Protect,
    /// Click-to-place spline of one kind (road, path, river, stream, ridge, valley, custom).
    Spline(SplineKind),
    Material,
    Objects,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Sculpt,
    Select,
    Splines,
    Materials,
    Objects,
}

impl Group {
    pub fn label(self) -> &'static str {
        match self {
            Group::Sculpt => "Sculpt",
            Group::Select => "Select",
            Group::Splines => "Splines",
            Group::Materials => "Materials",
            Group::Objects => "Objects",
        }
    }
}

pub const ALL: [ToolId; 21] = [
    ToolId::Sculpt(Tool::RaiseLower),
    ToolId::Sculpt(Tool::Smooth),
    ToolId::Sculpt(Tool::Flatten),
    ToolId::Sculpt(Tool::Clay),
    ToolId::Sculpt(Tool::Scrape),
    ToolId::Sculpt(Tool::Terrace),
    ToolId::Sculpt(Tool::Noise),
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
    ToolId::Material,
    ToolId::Objects,
];

impl ToolId {
    pub fn group(self) -> Group {
        match self {
            ToolId::Sculpt(_) | ToolId::Ramp | ToolId::Stamp => Group::Sculpt,
            ToolId::SelectRect | ToolId::SelectBrush | ToolId::Protect => Group::Select,
            ToolId::Spline(_) => Group::Splines,
            ToolId::Material => Group::Materials,
            ToolId::Objects => Group::Objects,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ToolId::Sculpt(t) => t.label(),
            ToolId::Ramp => "Ramp",
            ToolId::Stamp => "Stamp",
            ToolId::SelectRect => "Rectangle select",
            ToolId::SelectBrush => "Brush select",
            ToolId::Protect => "Protection mask",
            ToolId::Spline(k) => k.label(),
            ToolId::Material => "Paint material",
            ToolId::Objects => "Objects",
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
            ToolId::Objects => Q,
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
            ToolId::Ramp => "Click start, click end, then Enter or Apply.\nBuilds a straight ramp between two elevations.\nEsc cancels. Writes to the active layer.",
            ToolId::Stamp => "Click to place a height stamp (radius, rotation, intensity).\nCtrl: subtract · , and . rotate by 15°\nWrites to the active layer.",
            ToolId::SelectRect => "Drag a rectangle to select terrain.\nShift: add · Ctrl: subtract · soft edge from Feather.\nSelections limit sculpting and procedural operations.",
            ToolId::SelectBrush => "Paint the selection. Ctrl: erase.\nSelections limit sculpting and procedural operations.",
            ToolId::Protect => "Paint protection. Ctrl: erase.\nProtected terrain is never changed by sculpting, splines or procedural operations.",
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
            ToolId::Objects => "Click a mesh to select it; drag to move it over the terrain.\nDelete removes it. Meshes never change heights.",
        }
    }
}
