//! Terrain presets (F50): one click turns the current terrain into an environment. A preset adds an editable Noise
//! layer (relief and feature scale), replaces the ordered material rules (rock on cliffs, snow above the snow line,
//! high-ground and shore materials) and sets the sea level for coastal environments. All of it is one undo step and
//! stays editable (the noise layer can be regenerated or deleted; rules and water edited as usual).
//!
//! The 22 WorldForger environments use the relief, scale, cliff angle, snow line and materials of WorldForger's
//! `Config.Presets` (owner's own plugin); Desert is added here.

use crate::document::{Document, LayerSource};
use crate::material::{Material, MaterialRule};
use crate::noise::NoiseParams;

#[derive(Clone, Debug, PartialEq)]
pub struct TerrainPreset {
    pub name: &'static str,
    pub subtitle: &'static str,
    /// Height range of the noise, studs (amplitude = relief / 2).
    pub relief: f32,
    /// Feature size of the noise, studs.
    pub scale: f32,
    /// Slopes at least this steep show `rock`.
    pub cliff_deg: f32,
    /// Snow above this share of the relief (None = no snow).
    pub snow: Option<f32>,
    pub ground: Material,
    pub high: Material,
    pub rock: Material,
    pub shore: Material,
    /// Sea level as a share of the relief below the mid height (None = no sea).
    pub sea: Option<f32>,
    pub ridged: bool,
}

fn m(name: &str) -> Material {
    Material::from_enum_name(name).unwrap_or(Material::Grass)
}

#[allow(clippy::too_many_arguments)]
fn p(name: &'static str, subtitle: &'static str, relief: f32, scale: f32, cliff: f32, snow: Option<f32>, ground: &str, high: &str, rock: &str, shore: &str, sea: Option<f32>, ridged: bool) -> TerrainPreset {
    TerrainPreset { name, subtitle, relief, scale, cliff_deg: cliff, snow, ground: m(ground), high: m(high), rock: m(rock), shore: m(shore), sea, ridged }
}

/// Every preset, WorldForger order first, then the extras.
pub fn terrain_presets() -> Vec<TerrainPreset> {
    vec![
        p("Forest", "Rolling hills / river valley", 128.0, 300.0, 38.0, None, "Grass", "LeafyGrass", "Rock", "Sand", None, false),
        p("Alpine", "Ridges / snow / valley water", 320.0, 360.0, 44.0, Some(0.62), "Grass", "Ground", "Rock", "Ground", None, true),
        p("Islands", "Ocean / sandy coasts / hills", 168.0, 240.0, 42.0, None, "Grass", "LeafyGrass", "Rock", "Sand", Some(0.1), false),
        p("Tundra", "Snowfields / dark stone / water", 144.0, 310.0, 38.0, Some(0.14), "Ground", "Glacier", "Slate", "Ground", None, false),
        p("Wetlands", "Low islands / muddy channels", 48.0, 190.0, 44.0, None, "LeafyGrass", "Grass", "Rock", "Mud", Some(0.05), false),
        p("Plains", "Soft hills / broad river", 48.0, 440.0, 44.0, None, "Grass", "LeafyGrass", "Limestone", "Sand", None, false),
        p("Tropical Coast", "Coastal hills / wide beaches", 112.0, 360.0, 44.0, None, "Grass", "LeafyGrass", "Limestone", "Sand", Some(0.15), false),
        p("Volcanic", "Crater / basalt / dark beaches", 256.0, 360.0, 42.0, None, "Basalt", "Rock", "Basalt", "Slate", None, true),
        p("Rainforest", "Deep green ridges / broad valleys", 196.0, 380.0, 38.0, None, "LeafyGrass", "Grass", "Rock", "Sand", None, false),
        p("Taiga", "Boreal hills / scattered lake basins", 112.0, 380.0, 38.0, Some(0.86), "Grass", "LeafyGrass", "Rock", "Sand", None, false),
        p("Birch Woodland", "Gentle woodland / soft clearings", 76.0, 420.0, 38.0, None, "Grass", "Ground", "Rock", "Sand", None, false),
        p("Savanna", "Open plains / isolated rocky rises", 96.0, 480.0, 44.0, None, "Ground", "Grass", "Limestone", "Sand", None, false),
        p("Highlands", "Long ridges / grassy high country", 280.0, 440.0, 44.0, None, "Grass", "Ground", "Rock", "Ground", None, true),
        p("Foothills", "Broad rolling slopes / wide valleys", 156.0, 520.0, 38.0, None, "Grass", "LeafyGrass", "Rock", "Sand", None, false),
        p("Fjords", "Narrow sea channels / steep walls", 420.0, 380.0, 44.0, Some(0.82), "Grass", "Ground", "Slate", "Ground", Some(0.2), true),
        p("Glacial Valley", "Wide U-shaped valley / icy peaks", 440.0, 480.0, 44.0, Some(0.58), "Grass", "Glacier", "Rock", "Ground", None, true),
        p("Ice Shelf", "Fractured ice shelves / polar water", 48.0, 380.0, 38.0, Some(0.2), "Glacier", "Snow", "Glacier", "Glacier", Some(0.1), false),
        p("Alpine Lakes", "Mountain bowls / high rocky rims", 336.0, 380.0, 44.0, Some(0.76), "Grass", "Ground", "Rock", "Ground", None, true),
        p("Archipelago", "Many scattered islands / open water", 136.0, 260.0, 42.0, None, "Grass", "LeafyGrass", "Rock", "Sand", Some(0.25), false),
        p("Atoll", "Ring island / central lagoon", 40.0, 420.0, 44.0, None, "Grass", "LeafyGrass", "Limestone", "Sand", Some(0.15), false),
        p("Mangrove Coast", "Sheltered mud islands / tidal inlets", 36.0, 240.0, 44.0, None, "LeafyGrass", "Mud", "Rock", "Mud", Some(0.05), false),
        p("Caldera", "Broken crater rim / central lake", 300.0, 420.0, 42.0, None, "Rock", "Basalt", "Basalt", "Slate", None, true),
        p("Desert", "Dunes / mesas / dry washes", 96.0, 420.0, 40.0, None, "Sand", "Sandstone", "Sandstone", "Sand", None, false),
    ]
}

impl TerrainPreset {
    pub fn noise(&self, seed: u32) -> NoiseParams {
        NoiseParams { seed, feature_size: self.scale, amplitude: self.relief * 0.5, octaves: 5, persistence: 0.5, lacunarity: 2.0, ridged: self.ridged, tile: None }
    }

    /// Ordered rules for a terrain whose heights span `lo..hi` (relative): rock on cliffs, snow, high ground, shore.
    pub fn rules(&self, lo: f32, hi: f32, sea: Option<f32>) -> Vec<MaterialRule> {
        let span = (hi - lo).max(1.0);
        let mut rules = vec![MaterialRule { min_slope_deg: self.cliff_deg, ..MaterialRule::new(self.rock) }];
        if let Some(s) = self.snow {
            rules.push(MaterialRule { min_elevation: lo + span * s, ..MaterialRule::new(Material::Snow) });
        }
        rules.push(MaterialRule { min_elevation: lo + span * 0.6, ..MaterialRule::new(self.high) });
        if let Some(w) = sea {
            rules.push(MaterialRule { max_elevation: w + 3.0, ..MaterialRule::new(self.shore) });
        }
        rules
    }

    /// Adds the noise layer, sets rules, default material and sea level. `composite` is the terrain before the
    /// preset; the new rules are fitted to the terrain after it. Refused past the edition's layer limit.
    pub fn apply(&self, doc: &mut Document, ed: crate::Edition, composite: &crate::Heightfield, seed: u32) -> Result<u64, crate::Locked> {
        let params = self.noise(seed);
        let id = doc.add_user_layer(ed, &format!("{} terrain", self.name), LayerSource::Noise { params, scoped_to_selection: false }, None)?;
        let s = doc.spec;
        let (c, r) = (s.columns as usize, s.rows as usize);
        let mut delta = vec![0.0f32; c * r];
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        // Same formula as the Noise operation over the whole terrain (so regenerating the layer reproduces it):
        // amplitude × noise × (1 − protection).
        let protect = doc.protect.to_vec();
        for j in 0..r {
            for i in 0..c {
                let (x, z) = s.sample_xz(i as u32, j as u32);
                let d = params.amplitude * params.sample(x, z) * (1.0 - protect[j * c + i].clamp(0.0, 1.0));
                delta[j * c + i] = d;
                let h = composite.get(i as u32, j as u32) + d;
                (lo, hi) = (lo.min(h), hi.max(h));
            }
        }
        if let Some(l) = doc.layer_mut(id) {
            l.delta = crate::tiles::TiledRaster::from_slice(s.columns, s.rows, &delta);
        }
        let sea = self.sea.map(|f| (lo + hi) * 0.5 - (hi - lo) * f);
        doc.material_rules = self.rules(lo, hi, sea);
        doc.default_material = self.ground;
        doc.water_level = sea;
        doc.active_layer = id;
        Ok(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heightfield::{Heightfield, TerrainSpec};

    #[test]
    fn presets_are_complete_and_apply_as_one_editable_layer() {
        let all = terrain_presets();
        assert_eq!(all.len(), 23, "22 WorldForger environments + Desert");
        for n in ["Alpine", "Tropical Coast", "Desert", "Fjords"] {
            assert!(all.iter().any(|p| p.name == n), "{n}");
        }
        let base = Heightfield::flat(TerrainSpec::from_footprint(512.0, 512.0, 4.0).unwrap(), 0.0).unwrap();
        let mut d = Document::from_base(&base);
        let fj = all.iter().find(|p| p.name == "Fjords").unwrap();
        let id = fj.apply(&mut d, crate::Edition::Free, &base, 7).unwrap();
        assert!(matches!(d.layer(id).unwrap().source, LayerSource::Noise { .. }), "regenerable noise layer");
        let c = d.composite();
        let (lo, hi) = c.min_max();
        assert!(hi - lo > 50.0, "relief applied: {lo}..{hi}");
        assert!(d.water_level.is_some_and(|w| w > lo && w < hi), "sea inside the relief");
        assert_eq!(d.material_rules[0].material, fj.rock);
        assert!(d.material_rules.iter().any(|r| r.material == Material::Snow));
        assert_eq!(d.default_material, fj.ground);
        let desert = all.iter().find(|p| p.name == "Desert").unwrap();
        assert!(desert.sea.is_none() && desert.snow.is_none());
    }
}
