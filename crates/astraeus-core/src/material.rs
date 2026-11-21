//! Roblox terrain materials, the documented colormap key, and material rules.
//!
//! Colour key source: Roblox creator-docs `content/en-us/parts/terrain.md`,
//! "Heightmaps and colormaps" (read 2026-11-21). Studio picks the closest
//! listed colour, so exports must use these exact values with hard edges.
//!
//! Resolution order for each sample (deterministic):
//! 1. A painted override (anything other than [`NO_OVERRIDE`]) wins.
//! 2. Otherwise the first enabled rule, top to bottom, whose every condition matches.
//! 3. Otherwise the document's default material.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum Material {
    Asphalt,
    Basalt,
    Brick,
    Cobblestone,
    Concrete,
    CrackedLava,
    Glacier,
    Grass,
    Ground,
    Ice,
    LeafyGrass,
    Limestone,
    Mud,
    Pavement,
    Rock,
    Salt,
    Sand,
    Sandstone,
    Slate,
    Snow,
    WoodPlanks,
    Water,
}

/// Raster value meaning "no painted override".
pub const NO_OVERRIDE: u8 = 255;

impl Material {
    pub const ALL: [Material; 22] = [
        Material::Asphalt,
        Material::Basalt,
        Material::Brick,
        Material::Cobblestone,
        Material::Concrete,
        Material::CrackedLava,
        Material::Glacier,
        Material::Grass,
        Material::Ground,
        Material::Ice,
        Material::LeafyGrass,
        Material::Limestone,
        Material::Mud,
        Material::Pavement,
        Material::Rock,
        Material::Salt,
        Material::Sand,
        Material::Sandstone,
        Material::Slate,
        Material::Snow,
        Material::WoodPlanks,
        Material::Water,
    ];

    pub fn from_index(i: u8) -> Option<Material> {
        Self::ALL.get(i as usize).copied()
    }
    pub fn index(self) -> u8 {
        self as u8
    }
    /// Roblox `Enum.Material` name.
    pub fn enum_name(self) -> &'static str {
        match self {
            Material::Asphalt => "Asphalt",
            Material::Basalt => "Basalt",
            Material::Brick => "Brick",
            Material::Cobblestone => "Cobblestone",
            Material::Concrete => "Concrete",
            Material::CrackedLava => "CrackedLava",
            Material::Glacier => "Glacier",
            Material::Grass => "Grass",
            Material::Ground => "Ground",
            Material::Ice => "Ice",
            Material::LeafyGrass => "LeafyGrass",
            Material::Limestone => "Limestone",
            Material::Mud => "Mud",
            Material::Pavement => "Pavement",
            Material::Rock => "Rock",
            Material::Salt => "Salt",
            Material::Sand => "Sand",
            Material::Sandstone => "Sandstone",
            Material::Slate => "Slate",
            Material::Snow => "Snow",
            Material::WoodPlanks => "WoodPlanks",
            Material::Water => "Water",
        }
    }
    pub fn display_name(self) -> &'static str {
        match self {
            Material::CrackedLava => "Cracked Lava",
            Material::LeafyGrass => "Leafy Grass",
            Material::WoodPlanks => "Wood Planks",
            m => m.enum_name(),
        }
    }
    pub fn from_enum_name(s: &str) -> Option<Material> {
        Self::ALL.into_iter().find(|m| m.enum_name() == s)
    }
    /// Documented colormap key colour (sRGB).
    pub fn colormap_rgb(self) -> [u8; 3] {
        match self {
            Material::Asphalt => [115, 123, 107],
            Material::Basalt => [30, 30, 37],
            Material::Brick => [138, 86, 62],
            Material::Cobblestone => [132, 123, 90],
            Material::Concrete => [127, 102, 63],
            Material::CrackedLava => [232, 156, 74],
            Material::Glacier => [101, 176, 234],
            Material::Grass => [106, 127, 63],
            Material::Ground => [102, 92, 59],
            Material::Ice => [129, 194, 224],
            Material::LeafyGrass => [115, 132, 74],
            Material::Limestone => [206, 173, 148],
            Material::Mud => [58, 46, 36],
            Material::Pavement => [148, 148, 140],
            Material::Rock => [102, 108, 111],
            Material::Salt => [198, 189, 181],
            Material::Sand => [143, 126, 95],
            Material::Sandstone => [137, 90, 71],
            Material::Slate => [63, 127, 107],
            Material::Snow => [195, 199, 218],
            Material::WoodPlanks => [139, 109, 79],
            Material::Water => [12, 84, 92],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuleMask {
    Any,
    InsideSelection,
    OutsideSelection,
    InsideProtection,
    OutsideProtection,
}

impl RuleMask {
    pub const ALL: [RuleMask; 5] =
        [RuleMask::Any, RuleMask::InsideSelection, RuleMask::OutsideSelection, RuleMask::InsideProtection, RuleMask::OutsideProtection];
    pub fn label(self) -> &'static str {
        match self {
            RuleMask::Any => "Anywhere",
            RuleMask::InsideSelection => "Inside selection",
            RuleMask::OutsideSelection => "Outside selection",
            RuleMask::InsideProtection => "Inside protection",
            RuleMask::OutsideProtection => "Outside protection",
        }
    }
}

/// A rule matches when elevation, slope (degrees) and mask conditions all hold.
/// Mask conditions treat values ≥ 0.5 as inside.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MaterialRule {
    pub enabled: bool,
    pub material: Material,
    pub min_elevation: f32,
    pub max_elevation: f32,
    pub min_slope_deg: f32,
    pub max_slope_deg: f32,
    pub mask: RuleMask,
}

impl MaterialRule {
    pub fn new(material: Material) -> Self {
        Self {
            enabled: true,
            material,
            min_elevation: -1.0e6,
            max_elevation: 1.0e6,
            min_slope_deg: 0.0,
            max_slope_deg: 90.0,
            mask: RuleMask::Any,
        }
    }
    pub fn matches(&self, elevation: f32, slope_deg: f32, selection: f32, protection: f32) -> bool {
        self.enabled
            && elevation >= self.min_elevation
            && elevation <= self.max_elevation
            && slope_deg >= self.min_slope_deg
            && slope_deg <= self.max_slope_deg
            && match self.mask {
                RuleMask::Any => true,
                RuleMask::InsideSelection => selection >= 0.5,
                RuleMask::OutsideSelection => selection < 0.5,
                RuleMask::InsideProtection => protection >= 0.5,
                RuleMask::OutsideProtection => protection < 0.5,
            }
    }
}

/// Resolves one sample.
pub fn resolve(
    painted: u8,
    rules: &[MaterialRule],
    default: Material,
    elevation: f32,
    slope_deg: f32,
    selection: f32,
    protection: f32,
) -> Material {
    if let Some(m) = Material::from_index(painted) {
        return m;
    }
    rules.iter().find(|r| r.matches(elevation, slope_deg, selection, protection)).map_or(default, |r| r.material)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colormap_key_is_unique_and_complete() {
        let mut seen = std::collections::HashSet::new();
        for m in Material::ALL {
            assert!(seen.insert(m.colormap_rgb()), "{m:?} duplicate colour");
            assert_eq!(Material::from_index(m.index()), Some(m));
            assert_eq!(Material::from_enum_name(m.enum_name()), Some(m));
        }
        assert_eq!(Material::from_index(NO_OVERRIDE), None);
    }

    #[test]
    fn resolution_order() {
        let rules = vec![
            MaterialRule { min_slope_deg: 35.0, ..MaterialRule::new(Material::Rock) },
            MaterialRule { min_elevation: 100.0, ..MaterialRule::new(Material::Snow) },
        ];
        assert_eq!(resolve(NO_OVERRIDE, &rules, Material::Grass, 10.0, 5.0, 0.0, 0.0), Material::Grass);
        assert_eq!(resolve(NO_OVERRIDE, &rules, Material::Grass, 150.0, 5.0, 0.0, 0.0), Material::Snow);
        assert_eq!(resolve(NO_OVERRIDE, &rules, Material::Grass, 150.0, 40.0, 0.0, 0.0), Material::Rock, "first rule wins");
        assert_eq!(resolve(Material::Sand.index(), &rules, Material::Grass, 150.0, 40.0, 0.0, 0.0), Material::Sand, "paint wins");
    }
}
