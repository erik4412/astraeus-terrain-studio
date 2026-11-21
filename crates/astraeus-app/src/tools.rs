//! Tool identities, grouping and descriptions shown in the tool strip and tooltips.

use eframe::egui;

use astraeus_core::Tool;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ToolId {
    Sculpt(Tool),
    Ramp,
    Stamp,
    SelectRect,
    SelectBrush,
    Protect,
    Road,
    River,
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

pub const ALL: [ToolId; 16] = [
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
    ToolId::Road,
    ToolId::River,
    ToolId::Material,
    ToolId::Objects,
];

impl ToolId {
    pub fn group(self) -> Group {
        match self {
            ToolId::Sculpt(_) | ToolId::Ramp | ToolId::Stamp => Group::Sculpt,
            ToolId::SelectRect | ToolId::SelectBrush | ToolId::Protect => Group::Select,
            ToolId::Road | ToolId::River => Group::Splines,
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
            ToolId::Road => "Road",
            ToolId::River => "River",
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
            ToolId::Road => R,
            ToolId::River => V,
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
            ToolId::Road => "Click to add road points; drag points to move; click a segment to insert.\nDelete removes the selected point · Enter finishes.\nRoads grade the terrain until baked.",
            ToolId::River => "Click to add river points (upstream first); drag to move.\nPoint elevation = water surface. Rivers only carve.\nWater is preview only.",
            ToolId::Material => "Paint a Roblox material (hard edged). Ctrl: erase override.\nI: sample the material under the cursor.",
            ToolId::Objects => "Click a mesh to select it; drag to move it over the terrain.\nDelete removes it. Meshes never change heights.",
        }
    }
}
