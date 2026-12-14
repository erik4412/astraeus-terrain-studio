//! Biome painting (F61, Pro). A biome is a painted region (`mask.biome-<slug>` in `Document::veg_masks`, u8) plus
//! the material rules and plant layers that apply only inside it. Painting one biome lowers the others under the
//! brush, so biomes do not overlap. The first time a biome is painted its rules (with `region` set, placed above the
//! terrain-wide rules) and its plant layers (requiring the region mask) are added; both stay editable.

use crate::document::Document;
use crate::material::{Material, MaterialRule};
use crate::vegetation::presets::{Scene, scene};
use crate::vegetation::MaskRef;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Biome {
    Forest,
    Meadow,
    Alpine,
    Wetland,
    Desert,
}

impl Biome {
    pub const ALL: [Biome; 5] = [Biome::Forest, Biome::Meadow, Biome::Alpine, Biome::Wetland, Biome::Desert];

    pub fn label(self) -> &'static str {
        match self {
            Biome::Forest => "Forest",
            Biome::Meadow => "Meadow",
            Biome::Alpine => "Alpine",
            Biome::Wetland => "Wetland",
            Biome::Desert => "Desert",
        }
    }

    /// The region mask's payload id.
    pub fn mask_id(self) -> String {
        format!("mask.biome-{}", self.label().to_lowercase())
    }

    fn rules(self) -> Vec<MaterialRule> {
        let r = MaterialRule::new;
        let v = match self {
            Biome::Forest => vec![MaterialRule { min_slope_deg: 38.0, ..r(Material::Rock) }, MaterialRule { min_slope_deg: 20.0, ..r(Material::Ground) }, r(Material::LeafyGrass)],
            Biome::Meadow => vec![MaterialRule { min_slope_deg: 40.0, ..r(Material::Rock) }, r(Material::Grass)],
            Biome::Alpine => vec![MaterialRule { min_slope_deg: 32.0, ..r(Material::Slate) }, MaterialRule { min_slope_deg: 15.0, ..r(Material::Rock) }, r(Material::Snow)],
            Biome::Wetland => vec![MaterialRule { max_water_dist: 12.0, ..r(Material::Mud) }, r(Material::LeafyGrass)],
            Biome::Desert => vec![MaterialRule { min_slope_deg: 28.0, ..r(Material::Sandstone) }, r(Material::Sand)],
        };
        v.into_iter().map(|x| MaterialRule { region: Some(self.mask_id()), ..x }).collect()
    }

    fn scenes(self) -> &'static [Scene] {
        match self {
            Biome::Forest => &[Scene::ForestGroundCover],
            Biome::Meadow => &[Scene::Meadow, Scene::FlowerField],
            Biome::Alpine => &[Scene::AlpineSparse],
            Biome::Wetland => &[Scene::RiverbankReeds],
            Biome::Desert => &[],
        }
    }

    /// Whether this biome's rules are in the document.
    pub fn is_set_up(self, doc: &Document) -> bool {
        doc.material_rules.iter().any(|r| r.region.as_deref() == Some(self.mask_id().as_str()))
    }

    /// Adds the region mask (empty), the rules (above the terrain-wide ones) and the plant layers (each requiring the
    /// region). Plant layers stop at the vegetation layer limit. Does nothing when already set up.
    pub fn set_up(self, doc: &mut Document, seed: u32) {
        if self.is_set_up(doc) {
            return;
        }
        let (c, r) = (doc.spec.columns, doc.spec.rows);
        doc.veg_masks.entry(self.mask_id()).or_insert_with(|| crate::tiles::TiledRaster::new(c, r, 0u8));
        let mut rules = self.rules();
        rules.append(&mut doc.material_rules);
        doc.material_rules = rules;
        for sc in self.scenes() {
            let (layers, _) = scene(*sc, seed);
            for mut l in layers {
                if doc.vegetation.len() >= crate::vegetation::MAX_LAYERS {
                    break;
                }
                l.name = format!("{} · {}", self.label(), l.name);
                l.rules.masks.require.push(MaskRef { payload: self.mask_id(), threshold: 0.5 });
                doc.vegetation.push(l);
            }
        }
    }

    /// Removes the biome: its region mask, rules and plant layers.
    pub fn remove(self, doc: &mut Document) {
        let id = self.mask_id();
        doc.veg_masks.remove(&id);
        doc.material_rules.retain(|r| r.region.as_deref() != Some(id.as_str()));
        doc.vegetation.retain(|l| !l.rules.masks.require.iter().any(|m| m.payload == id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heightfield::{Heightfield, TerrainSpec};

    #[test]
    fn a_biome_paints_its_own_materials_and_plants() {
        let h = Heightfield::flat(TerrainSpec::from_footprint(128.0, 128.0, 4.0).unwrap(), 10.0).unwrap();
        let mut d = Document::from_base(&h);
        d.material_rules = vec![MaterialRule::new(Material::Ground)]; // terrain-wide rule below the biome's
        Biome::Desert.set_up(&mut d, 3);
        Biome::Meadow.set_up(&mut d, 3);
        Biome::Meadow.set_up(&mut d, 3); // idempotent
        assert_eq!(d.material_rules.iter().filter(|r| r.region.is_some()).count(), 2 + 2);
        assert!(d.vegetation.iter().all(|l| l.rules.masks.require.iter().any(|m| m.payload == Biome::Meadow.mask_id())));
        assert!(!d.vegetation.is_empty() && d.vegetation.iter().all(|l| l.validate().is_ok()));
        // Paint the desert on the left half.
        d.veg_masks.get_mut(&Biome::Desert.mask_id()).unwrap().update_rect(crate::Rect { x0: 0, y0: 0, x1: 16, y1: 32 }, |_, _, v| *v = 255);
        let mut m = Vec::new();
        d.resolve_materials(&h, d.spec.full_rect(), &mut m);
        assert_eq!(m[5 * 32 + 3], Material::Sand.index(), "desert inside its region");
        assert_eq!(m[5 * 32 + 28], Material::Ground.index(), "terrain-wide rule outside every biome");
        Biome::Desert.remove(&mut d);
        assert!(!d.veg_masks.contains_key(&Biome::Desert.mask_id()) && !Biome::Desert.is_set_up(&d));
    }
}
