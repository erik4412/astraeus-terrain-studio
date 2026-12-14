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

    /// How the material reads on screen in Roblox (sRGB), for the material view and paint swatches only.
    /// The colormap key above is the tint Roblox multiplies onto its textures, so it is much duller than
    /// the rendered ground. Never exported.
    pub fn display_rgb(self) -> [u8; 3] {
        match self {
            Material::Asphalt => [86, 90, 88],
            Material::Basalt => [54, 52, 58],
            Material::Brick => [164, 90, 64],
            Material::Cobblestone => [142, 134, 112],
            Material::Concrete => [156, 146, 126],
            Material::CrackedLava => [206, 104, 44],
            Material::Glacier => [150, 206, 240],
            Material::Grass => [118, 148, 78],
            Material::Ground => [128, 112, 88],
            Material::Ice => [188, 224, 242],
            Material::LeafyGrass => [96, 130, 66],
            Material::Limestone => [216, 198, 170],
            Material::Mud => [86, 70, 56],
            Material::Pavement => [152, 152, 148],
            Material::Rock => [120, 122, 124],
            Material::Salt => [218, 214, 206],
            Material::Sand => [208, 188, 146],
            Material::Sandstone => [188, 122, 84],
            Material::Slate => [80, 96, 92],
            Material::Snow => [224, 230, 240],
            Material::WoodPlanks => [154, 114, 74],
            Material::Water => [32, 112, 132],
        }
    }

    /// How much the material's surface varies (0 = uniform, 1 = strongly mottled), for the material view.
    pub fn variation(self) -> f32 {
        match self {
            Material::Snow | Material::Salt | Material::Water => 0.05,
            Material::Asphalt | Material::Ice | Material::Glacier | Material::Concrete | Material::Pavement => 0.08,
            Material::Sand | Material::Limestone | Material::Basalt => 0.12,
            Material::Brick | Material::Mud | Material::Slate | Material::WoodPlanks | Material::Sandstone => 0.16,
            Material::Ground | Material::Rock | Material::Cobblestone => 0.2,
            Material::Grass | Material::LeafyGrass => 0.24,
            Material::CrackedLava => 0.32,
        }
    }

    /// Linear RGB for the material view. `tint` is a Roblox MaterialColor override (sRGB 0–1, from seasons
    /// or tints): it scales the rendered look by the same ratio it changes the default tint, so a season
    /// recolours the view the way Studio would.
    pub fn display_linear(self, tint: Option<[f32; 3]>) -> [f32; 3] {
        let d = self.display_rgb().map(|v| srgb_to_linear(v as f32 / 255.0));
        let Some(t) = tint else { return d };
        let k = self.colormap_rgb().map(|v| srgb_to_linear(v as f32 / 255.0));
        std::array::from_fn(|i| (srgb_to_linear(t[i].clamp(0.0, 1.0)) * d[i] / k[i].max(1e-3)).clamp(0.0, 1.0))
    }
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

#[cfg(test)]
mod display_tests {
    use super::*;

    #[test]
    fn default_tint_gives_the_display_colour_and_a_season_tint_shifts_it() {
        for m in Material::ALL {
            let key = m.colormap_rgb().map(|v| v as f32 / 255.0);
            let a = m.display_linear(None);
            let b = m.display_linear(Some(key));
            assert!(a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-4), "{m:?}");
        }
        // An autumn-orange grass tint makes the view redder than default grass.
        let autumn = Material::Grass.display_linear(Some([0.6, 0.45, 0.2]));
        assert!(autumn[0] > Material::Grass.display_linear(None)[0]);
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
    /// Distance to water in studs (F60): ocean, lakes and filling rivers. Defaults: any distance.
    #[serde(default)]
    pub min_water_dist: f32,
    #[serde(default = "no_limit")]
    pub max_water_dist: f32,
    /// Biome region (F61): the rule applies only where this plant mask (`mask.<id>` in `Document::veg_masks`) is
    /// at least half on. None = everywhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    /// Noise mix (F70): a second material scattered through the rule's area.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mix: Option<MaterialMix>,
}

fn no_limit() -> f32 {
    1.0e6
}

/// Material mixer (F70): `material` shows where two octaves of gradient noise (feature size `scale` studs, `seed`)
/// fall below `amount` (0 = never, 1 = everywhere, 0.5 ≈ half). Positions are world studs, so the pattern is stable.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct MaterialMix {
    pub material: Material,
    pub amount: f32,
    pub scale: f32,
    pub seed: u32,
}

impl MaterialMix {
    pub fn new(material: Material) -> Self {
        Self { material, amount: 0.35, scale: 24.0, seed: 1 }
    }
    pub fn covers(&self, x: f32, z: f32) -> bool {
        if self.amount.is_nan() || self.amount <= 0.0 {
            return false;
        }
        if self.amount >= 1.0 {
            return true;
        }
        let s = if self.scale.is_finite() { self.scale.max(1.0) } else { 24.0 };
        let v = crate::noise::perlin(x / s, z / s, self.seed) + 0.5 * crate::noise::perlin(2.0 * x / s, 2.0 * z / s, self.seed.wrapping_add(7919));
        0.5 + 0.5 * (v / 0.75).clamp(-1.0, 1.0) < self.amount
    }
    fn clamped(self) -> Self {
        let fix = |v: f32, lo: f32, hi: f32, d: f32| if v.is_finite() { v.clamp(lo, hi) } else { d };
        Self { amount: fix(self.amount, 0.0, 1.0, 0.0), scale: fix(self.scale, 1.0, 4096.0, 24.0), ..self }
    }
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
            min_water_dist: 0.0,
            max_water_dist: 1.0e6,
            region: None,
            mix: None,
        }
    }
    /// The rule's material at world position (x, z), with its noise mix (F70).
    pub fn material_at(&self, x: f32, z: f32) -> Material {
        match self.mix {
            Some(m) if m.covers(x, z) => m.material,
            _ => self.material,
        }
    }
    /// Whether the rule depends on the distance to water (resolution then computes it).
    pub fn uses_water(&self) -> bool {
        self.enabled && (self.min_water_dist > 0.0 || self.max_water_dist < 1.0e6)
    }
    /// `water_dist` is the distance to the nearest water in studs (large when there is none).
    pub fn matches(&self, elevation: f32, slope_deg: f32, selection: f32, protection: f32, water_dist: f32) -> bool {
        self.enabled
            && elevation >= self.min_elevation
            && elevation <= self.max_elevation
            && slope_deg >= self.min_slope_deg
            && slope_deg <= self.max_slope_deg
            && water_dist >= self.min_water_dist
            && (self.max_water_dist >= 1.0e6 || water_dist <= self.max_water_dist) // 1e6 = no limit, even with no water
            && match self.mask {
                RuleMask::Any => true,
                RuleMask::InsideSelection => selection >= 0.5,
                RuleMask::OutsideSelection => selection < 0.5,
                RuleMask::InsideProtection => protection >= 0.5,
                RuleMask::OutsideProtection => protection < 0.5,
            }
    }
}

/// `format` of a material rule preset file (`.astrules`, F60).
pub const RULES_FORMAT: &str = "astraeus-material-rules";

/// Ordered rules + default material, saved and shared as a small JSON file (F60).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RuleSet {
    pub format: String,
    pub version: u32,
    pub name: String,
    pub default_material: Material,
    pub rules: Vec<MaterialRule>,
}

impl RuleSet {
    pub fn new(name: impl Into<String>, default_material: Material, rules: Vec<MaterialRule>) -> Self {
        Self { format: RULES_FORMAT.into(), version: 1, name: name.into(), default_material, rules }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("rules serialise")
    }

    /// Reads a shared rule file: format and version checked, at most 64 rules, every number finite and clamped
    /// (elevations ±1e6, slopes 0–90°, water distance 0–1e6), name ≤ 80 characters without control characters.
    pub fn from_json(text: &str) -> Result<Self, String> {
        if text.len() > 256 * 1024 {
            return Err("not a rules file (too large)".into());
        }
        let mut r: RuleSet = serde_json::from_str(text).map_err(|e| format!("not a rules file: {e}"))?;
        if r.format != RULES_FORMAT || r.version != 1 {
            return Err("not an Astraeus material rules file (version 1)".into());
        }
        if r.rules.len() > 64 {
            return Err("more than 64 rules".into());
        }
        r.name = r.name.chars().filter(|c| !c.is_control()).take(80).collect();
        let fix = |v: f32, lo: f32, hi: f32, d: f32| if v.is_finite() { v.clamp(lo, hi) } else { d };
        for x in &mut r.rules {
            x.min_elevation = fix(x.min_elevation, -1.0e6, 1.0e6, -1.0e6);
            x.max_elevation = fix(x.max_elevation, -1.0e6, 1.0e6, 1.0e6);
            x.min_slope_deg = fix(x.min_slope_deg, 0.0, 90.0, 0.0);
            x.max_slope_deg = fix(x.max_slope_deg, 0.0, 90.0, 90.0);
            x.min_water_dist = fix(x.min_water_dist, 0.0, 1.0e6, 0.0);
            x.max_water_dist = fix(x.max_water_dist, 0.0, 1.0e6, 1.0e6);
            x.mix = x.mix.map(MaterialMix::clamped);
        }
        Ok(r)
    }
}

/// Built-in rule sets (F60) fitted to a terrain whose heights span `lo..hi` (relative to the datum).
pub fn builtin_rule_sets(lo: f32, hi: f32) -> Vec<RuleSet> {
    let at = |f: f32| lo + (hi - lo).max(1.0) * f;
    let r = MaterialRule::new;
    vec![
        RuleSet::new("Temperate", Material::Grass, vec![
            MaterialRule { min_slope_deg: 38.0, ..r(Material::Rock) },
            MaterialRule { min_elevation: at(0.85), ..r(Material::Snow) },
            MaterialRule { max_water_dist: 8.0, ..r(Material::Sand) },
            MaterialRule { min_slope_deg: 22.0, ..r(Material::Ground) },
        ]),
        RuleSet::new("Alpine", Material::Grass, vec![
            MaterialRule { min_slope_deg: 34.0, ..r(Material::Slate) },
            MaterialRule { min_elevation: at(0.65), ..r(Material::Snow) },
            MaterialRule { min_elevation: at(0.45), ..r(Material::Ground) },
        ]),
        RuleSet::new("Desert", Material::Sand, vec![
            MaterialRule { min_slope_deg: 30.0, ..r(Material::Sandstone) },
            MaterialRule { max_water_dist: 12.0, ..r(Material::Grass) },
            MaterialRule { min_elevation: at(0.7), ..r(Material::Sandstone) },
        ]),
        RuleSet::new("Tropical", Material::LeafyGrass, vec![
            MaterialRule { min_slope_deg: 40.0, ..r(Material::Limestone) },
            MaterialRule { max_water_dist: 16.0, ..r(Material::Sand) },
            MaterialRule { min_elevation: at(0.6), ..r(Material::Grass) },
        ]),
        RuleSet::new("Wetland", Material::LeafyGrass, vec![
            MaterialRule { max_water_dist: 10.0, ..r(Material::Mud) },
            MaterialRule { min_slope_deg: 30.0, ..r(Material::Ground) },
        ]),
        RuleSet::new("Volcanic", Material::Basalt, vec![
            MaterialRule { min_slope_deg: 32.0, ..r(Material::Rock) },
            MaterialRule { min_elevation: at(0.8), ..r(Material::CrackedLava) },
            MaterialRule { max_water_dist: 8.0, ..r(Material::Slate) },
        ]),
        RuleSet::new("Arctic", Material::Snow, vec![
            MaterialRule { min_slope_deg: 35.0, ..r(Material::Slate) },
            MaterialRule { max_water_dist: 10.0, ..r(Material::Glacier) },
        ]),
    ]
}

/// Snow line (F72, Pro): Snow where the terrain is at least `height` (± `fuzz` studs of noise, so the edge is ragged)
/// and no steeper than `max_slope_deg`. Painted overrides and spline materials still win; it sits above the rules.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SnowLine {
    pub height: f32,
    pub fuzz: f32,
    pub max_slope_deg: f32,
}

impl SnowLine {
    pub fn new(height: f32) -> Self {
        Self { height, fuzz: 6.0, max_slope_deg: 40.0 }
    }
    pub fn covers(&self, x: f32, z: f32, h: f32, slope_deg: f32) -> bool {
        if slope_deg > self.max_slope_deg {
            return false;
        }
        let n = crate::noise::perlin(x / 48.0, z / 48.0, 0x5A0) + 0.5 * crate::noise::perlin(x / 16.0, z / 16.0, 0x5A1);
        h >= self.height + self.fuzz * (n / 0.75).clamp(-1.0, 1.0)
    }
    /// A loaded snow line: None when the height is not finite; fuzz 0–1000 studs, slope 0–90°.
    pub fn sanitized(self) -> Option<Self> {
        let fix = |v: f32, lo: f32, hi: f32, d: f32| if v.is_finite() { v.clamp(lo, hi) } else { d };
        self.height.is_finite().then(|| Self { fuzz: fix(self.fuzz, 0.0, 1000.0, 6.0), max_slope_deg: fix(self.max_slope_deg, 0.0, 90.0, 40.0), ..self })
    }
}

/// Most stops in a height gradient (F71).
pub const MAX_GRADIENT_STOPS: usize = 16;

/// A height gradient stop (F71): `material` from `height` (studs, relative to the datum) up to the next stop.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct GradientStop {
    pub height: f32,
    pub material: Material,
}

/// The gradient's material at height `h` (stops sorted by height): the highest stop at or below `h`, and the lowest
/// stop's material below it. None when there are no stops.
pub fn gradient_at(stops: &[GradientStop], h: f32) -> Option<Material> {
    let first = stops.first()?;
    Some(stops.iter().rev().find(|s| s.height <= h).unwrap_or(first).material)
}

/// Sorts loaded or edited stops by height, drops non-finite ones and keeps at most [`MAX_GRADIENT_STOPS`].
pub fn tidy_gradient(stops: &mut Vec<GradientStop>) {
    stops.retain(|s| s.height.is_finite());
    stops.sort_by(|a, b| a.height.total_cmp(&b.height));
    stops.truncate(MAX_GRADIENT_STOPS);
}

/// `format` of a material preset file (`.astmatset`, F69).
pub const MATERIAL_PRESET_FORMAT: &str = "astraeus-material-preset";

/// A material preset (F69, Pro): swaps several materials for others (painted overrides, rules and the default
/// material; each sample is remapped once, no chains) and sets Roblox material colours. Shared as a small JSON file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MaterialPreset {
    pub format: String,
    pub version: u32,
    pub name: String,
    /// `[from, to]` pairs; the first pair for a material wins.
    pub remap: Vec<(Material, Material)>,
    /// Roblox `Enum.Material` name → colour (merged into `roblox.terrain_settings.material_colors`).
    #[serde(default)]
    pub colors: std::collections::BTreeMap<String, [f32; 3]>,
}

impl MaterialPreset {
    pub fn new(name: impl Into<String>, remap: Vec<(Material, Material)>, colors: &[(Material, [u8; 3])]) -> Self {
        let colors = colors.iter().map(|(m, c)| (m.enum_name().to_string(), c.map(|v| v as f32 / 255.0))).collect();
        Self { format: MATERIAL_PRESET_FORMAT.into(), version: 1, name: name.into(), remap, colors }
    }
    pub fn map(&self, m: Material) -> Material {
        self.remap.iter().find(|(a, _)| *a == m).map_or(m, |(_, b)| *b)
    }
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("preset serialises")
    }
    /// Reads a shared preset: format and version checked, ≤ 64 pairs and colours, colour keys must be material
    /// names, channels clamped to 0..=1, name ≤ 80 characters without control characters.
    pub fn from_json(text: &str) -> Result<Self, String> {
        if text.len() > 64 * 1024 {
            return Err("not a material preset (too large)".into());
        }
        let mut p: MaterialPreset = serde_json::from_str(text).map_err(|e| format!("not a material preset: {e}"))?;
        if p.format != MATERIAL_PRESET_FORMAT || p.version != 1 {
            return Err("not an Astraeus material preset (version 1)".into());
        }
        if p.remap.len() > 64 || p.colors.len() > 64 {
            return Err("more than 64 entries".into());
        }
        if let Some(k) = p.colors.keys().find(|k| Material::from_enum_name(k).is_none()) {
            return Err(format!("unknown material '{}'", k.chars().take(40).collect::<String>()));
        }
        p.name = p.name.chars().filter(|c| !c.is_control()).take(80).collect();
        for c in p.colors.values_mut() {
            *c = c.map(|v| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 });
        }
        Ok(p)
    }
}

/// Built-in material presets (F69).
pub fn builtin_material_presets() -> Vec<MaterialPreset> {
    use Material::*;
    vec![
        MaterialPreset::new("Autumn", vec![(Grass, LeafyGrass), (Mud, Ground)], &[(LeafyGrass, [176, 112, 44]), (Ground, [112, 82, 56])]),
        MaterialPreset::new(
            "Volcanic",
            vec![(Grass, Ground), (LeafyGrass, Ground), (Ground, Basalt), (Rock, Basalt), (Sand, Slate), (Mud, CrackedLava), (Snow, Rock)],
            &[(Ground, [70, 60, 54]), (Basalt, [44, 42, 44])],
        ),
        MaterialPreset::new("Arctic", vec![(Grass, Snow), (LeafyGrass, Snow), (Ground, Snow), (Sand, Snow), (Mud, Ice), (Rock, Slate)], &[(Snow, [236, 242, 248])]),
    ]
}

/// Wet shore rules (F73): Mud within `width` studs of water (gentle slopes, patches of Ground), then damp Ground out
/// to twice the width with patches of Mud. Meant to go above the other rules; both stay editable.
pub fn wet_shore_rules(width: f32) -> Vec<MaterialRule> {
    let w = if width.is_finite() { width.clamp(1.0, 1000.0) } else { 8.0 };
    let mix = |m, amount| Some(MaterialMix { amount, scale: 12.0, seed: 73, material: m });
    vec![
        MaterialRule { max_water_dist: w, max_slope_deg: 25.0, mix: mix(Material::Ground, 0.25), ..MaterialRule::new(Material::Mud) },
        MaterialRule { max_water_dist: 2.0 * w, max_slope_deg: 30.0, mix: mix(Material::Mud, 0.3), ..MaterialRule::new(Material::Ground) },
    ]
}

/// Resolves one sample (without biome regions; `Document::resolve_materials` adds those).
#[allow(clippy::too_many_arguments)]
pub fn resolve(
    painted: u8,
    rules: &[MaterialRule],
    default: Material,
    elevation: f32,
    slope_deg: f32,
    selection: f32,
    protection: f32,
    water_dist: f32,
) -> Material {
    if let Some(m) = Material::from_index(painted) {
        return m;
    }
    rules.iter().find(|r| r.matches(elevation, slope_deg, selection, protection, water_dist)).map_or(default, |r| r.material)
}

/// Most custom material slots per project (F65).
pub const MAX_MATERIAL_SLOTS: usize = 32;

/// A custom material slot (F65, Pro): a named look over one Roblox base material. Terrain cells store the base
/// material; the slot's colour becomes that material's Roblox colour, so only one slot per base can show in Roblox.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MaterialSlot {
    pub name: String,
    pub base: Material,
    pub color: [f32; 3],
    /// Texture set (F67, Pro): Roblox asset ids the user already uploaded (colour, normal, roughness map).
    /// Only references; the app never uploads anything.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_map: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normal_map: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roughness_map: Option<u64>,
}

impl MaterialSlot {
    pub fn new(name: impl Into<String>, base: Material, color: [f32; 3]) -> Self {
        Self { name: name.into(), base, color, color_map: None, normal_map: None, roughness_map: None }
    }
    /// Clamps a loaded slot: name ≤ 80 visible characters, colour channels in 0..=1 (NaN → 0), asset ids > 0.
    pub fn sanitized(mut self) -> Self {
        self.name = self.name.chars().filter(|c| !c.is_control()).take(80).collect();
        self.color = self.color.map(|c| if c.is_finite() { c.clamp(0.0, 1.0) } else { 0.0 });
        for t in [&mut self.color_map, &mut self.normal_map, &mut self.roughness_map] {
            *t = t.filter(|&id| id > 0);
        }
        self
    }
    pub fn has_textures(&self) -> bool {
        self.color_map.is_some() || self.normal_map.is_some() || self.roughness_map.is_some()
    }
}

/// Parses a Roblox asset id as typed or pasted: `123`, `rbxassetid://123` or a `…?id=123` / `…/asset/123` URL.
pub fn parse_asset_id(text: &str) -> Option<u64> {
    let t = text.trim();
    let t = t.strip_prefix("rbxassetid://").unwrap_or(t);
    let t = t.rsplit(['=', '/']).next().unwrap_or(t);
    (!t.is_empty() && t.len() <= 20 && t.bytes().all(|b| b.is_ascii_digit())).then(|| t.parse().ok()).flatten().filter(|&id| id > 0)
}

/// Base materials used by more than one slot (Roblox has one colour per material, so the later slot wins).
pub fn shared_bases(slots: &[MaterialSlot]) -> Vec<Material> {
    let mut v: Vec<Material> = slots.iter().map(|s| s.base).filter(|b| slots.iter().filter(|s| s.base == *b).count() > 1).collect();
    v.sort_by_key(|m| m.index());
    v.dedup();
    v
}

/// Picker label: the last slot on `m` (the one that shows), e.g. "Moss (Grass)", else the Roblox name.
pub fn slot_label(slots: &[MaterialSlot], m: Material) -> String {
    match slots.iter().rev().find(|s| s.base == m) {
        Some(s) => format!("{} ({})", s.name, m.display_name()),
        None => m.display_name().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots_flag_shared_bases_and_label_the_visible_one() {
        let s = |n: &str, b| MaterialSlot::new(n, b, [0.2, 0.4, 0.1]);
        let slots = vec![s("Moss", Material::Grass), s("Ash", Material::Basalt), s("Lichen", Material::Grass)];
        assert_eq!(shared_bases(&slots), vec![Material::Grass]);
        assert_eq!(shared_bases(&slots[..2]), vec![]);
        assert_eq!(slot_label(&slots, Material::Grass), "Lichen (Grass)");
        assert_eq!(slot_label(&slots, Material::Rock), "Rock");
        let bad = MaterialSlot { color_map: Some(0), normal_map: Some(7), ..MaterialSlot::new("a\u{7}b".repeat(60), Material::Rock, [f32::NAN, 2.0, -1.0]) }.sanitized();
        assert_eq!((bad.name.chars().count(), bad.color), (80, [0.0, 1.0, 0.0]));
        assert_eq!((bad.color_map, bad.normal_map), (None, Some(7)));
        let old: MaterialSlot = serde_json::from_str(r#"{"name":"Moss","base":"Grass","color":[0,1,0]}"#).unwrap();
        assert!(!old.has_textures(), "F65 slots load without textures");
    }

    #[test]
    fn material_presets_map_once_and_files_are_checked() {
        let presets = builtin_material_presets();
        assert_eq!(presets.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Autumn", "Volcanic", "Arctic"]);
        let v = &presets[1];
        assert_eq!((v.map(Material::Grass), v.map(Material::Ground), v.map(Material::Water)), (Material::Ground, Material::Basalt, Material::Water), "no chains");
        for p in &presets {
            assert_eq!(&MaterialPreset::from_json(&p.to_json()).unwrap(), p);
        }
        let evil = presets[0].to_json().replace("\"Autumn\"", "\"A\\u0007\"").replace("0.6901961", "7.0");
        let back = MaterialPreset::from_json(&evil).unwrap();
        assert_eq!((back.name.as_str(), back.colors["LeafyGrass"][0]), ("A", 1.0));
        assert!(MaterialPreset::from_json(&presets[0].to_json().replace("\"LeafyGrass\": [", "\"Lava\": [")).is_err(), "unknown colour key");
        assert!(MaterialPreset::from_json("{}").is_err());
    }

    #[test]
    fn wet_shore_is_mud_then_damp_ground() {
        let rules = wet_shore_rules(8.0);
        let at = |d: f32, slope: f32| rules.iter().find(|r| r.matches(0.0, slope, 0.0, 0.0, d)).map(|r| r.material);
        assert_eq!((at(2.0, 5.0), at(12.0, 5.0), at(30.0, 5.0), at(2.0, 50.0)), (Some(Material::Mud), Some(Material::Ground), None, None));
        assert!(rules.iter().all(|r| r.uses_water()) && wet_shore_rules(f32::NAN)[0].max_water_dist == 8.0);
    }

    #[test]
    fn height_gradient_bands() {
        let st = |height, material| GradientStop { height, material };
        let mut g = vec![st(80.0, Material::Snow), st(f32::NAN, Material::Mud), st(0.0, Material::Sand), st(10.0, Material::Grass)];
        tidy_gradient(&mut g);
        assert_eq!(g.iter().map(|s| s.material).collect::<Vec<_>>(), [Material::Sand, Material::Grass, Material::Snow]);
        let at = |h| gradient_at(&g, h).unwrap();
        assert_eq!((at(-50.0), at(0.0), at(9.9), at(10.0), at(500.0)), (Material::Sand, Material::Sand, Material::Sand, Material::Grass, Material::Snow));
        assert_eq!(gradient_at(&[], 3.0), None);
    }

    #[test]
    fn noise_mix_covers_about_the_amount_and_is_stable() {
        let share = |amount: f32| {
            let m = MaterialMix { amount, ..MaterialMix::new(Material::LeafyGrass) };
            let n = (0..200).flat_map(|j| (0..200).map(move |i| (i, j))).filter(|&(i, j)| m.covers(i as f32 * 4.0, j as f32 * 4.0)).count();
            n as f32 / 40000.0
        };
        let (a, b, c, d) = (share(0.0), share(0.25), share(0.5), share(1.0));
        assert_eq!((a, d), (0.0, 1.0));
        assert!(b < c && (0.35..0.65).contains(&c), "monotonic and about half at 0.5: {b} {c}");
        let rule = MaterialRule { mix: Some(MaterialMix { amount: 1.0, ..MaterialMix::new(Material::Mud) }), ..MaterialRule::new(Material::Grass) };
        assert_eq!((rule.material_at(3.0, 9.0), MaterialRule::new(Material::Grass).material_at(3.0, 9.0)), (Material::Mud, Material::Grass));
        let set = RuleSet::new("m", Material::Grass, vec![MaterialRule { mix: Some(MaterialMix { amount: 9.0, scale: 1.0e9, ..MaterialMix::new(Material::Mud) }), ..rule }]);
        let back = RuleSet::from_json(&set.to_json()).unwrap();
        assert_eq!(back.rules[0].mix.map(|m| (m.amount, m.scale)), Some((1.0, 4096.0)), "mix values clamped on load");
    }

    #[test]
    fn asset_ids_parse_from_common_forms() {
        for t in ["123456", " rbxassetid://123456 ", "https://www.roblox.com/asset/?id=123456", "https://create.roblox.com/store/asset/123456"] {
            assert_eq!(parse_asset_id(t), Some(123456), "{t}");
        }
        for t in ["", "0", "12a", "rbxassetid://", "99999999999999999999999", "-5"] {
            assert_eq!(parse_asset_id(t), None, "{t}");
        }
    }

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
    fn rule_sets_round_trip_and_hostile_files_are_clamped() {
        for s in builtin_rule_sets(0.0, 200.0) {
            assert_eq!(RuleSet::from_json(&s.to_json()).unwrap(), s, "{}", s.name);
        }
        let mut evil = RuleSet::new("x\u{7}", Material::Grass, vec![MaterialRule { min_slope_deg: -40.0, max_water_dist: f32::INFINITY, ..MaterialRule::new(Material::Rock) }]).to_json();
        evil = evil.replace("-40.0", "-40");
        let r = RuleSet::from_json(&evil.replace("null", "1e30")).unwrap();
        assert_eq!((r.name.as_str(), r.rules[0].min_slope_deg), ("x", 0.0));
        assert!(RuleSet::from_json("{}").is_err());
    }

    #[test]
    fn resolution_order() {
        let rules = vec![
            MaterialRule { min_slope_deg: 35.0, ..MaterialRule::new(Material::Rock) },
            MaterialRule { min_elevation: 100.0, ..MaterialRule::new(Material::Snow) },
        ];
        let far = f32::MAX;
        assert_eq!(resolve(NO_OVERRIDE, &rules, Material::Grass, 10.0, 5.0, 0.0, 0.0, far), Material::Grass);
        assert_eq!(resolve(NO_OVERRIDE, &rules, Material::Grass, 150.0, 5.0, 0.0, 0.0, far), Material::Snow);
        assert_eq!(resolve(NO_OVERRIDE, &rules, Material::Grass, 150.0, 40.0, 0.0, 0.0, far), Material::Rock, "first rule wins");
        assert_eq!(resolve(Material::Sand.index(), &rules, Material::Grass, 150.0, 40.0, 0.0, 0.0, far), Material::Sand, "paint wins");
        // Water distance (F60): mud within 8 studs of water, nothing changes far away.
        let wet = vec![MaterialRule { max_water_dist: 8.0, ..MaterialRule::new(Material::Mud) }];
        assert_eq!(resolve(NO_OVERRIDE, &wet, Material::Grass, 0.0, 0.0, 0.0, 0.0, 4.0), Material::Mud);
        assert_eq!(resolve(NO_OVERRIDE, &wet, Material::Grass, 0.0, 0.0, 0.0, 0.0, far), Material::Grass);
        let old: MaterialRule = serde_json::from_str(r#"{"enabled":true,"material":"Rock","min_elevation":0,"max_elevation":1,"min_slope_deg":0,"max_slope_deg":90,"mask":"Any"}"#).unwrap();
        assert!(!old.uses_water() && old.max_water_dist == 1.0e6, "rules saved before F60 load without a water condition");
    }
}
