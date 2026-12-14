//! Project templates (F110, Free): a starting terrain for a kind of game. Each template is a base heightfield plus,
//! where it fits, an F50 terrain preset (an editable Noise layer, material rules and sea level); everything stays
//! editable like any other project.

use crate::document::Document;
use crate::heightfield::{Heightfield, TerrainSpec};
use crate::material::{Material, MaterialRule};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Template {
    Island,
    Arena,
    Obby,
    OpenWorld,
}

impl Template {
    pub const ALL: [Template; 4] = [Template::Island, Template::Arena, Template::Obby, Template::OpenWorld];

    pub fn label(self) -> &'static str {
        match self {
            Template::Island => "Island",
            Template::Arena => "Arena",
            Template::Obby => "Obby course",
            Template::OpenWorld => "Open world",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Template::Island => "A hilly island in the sea with sandy shores",
            Template::Arena => "A flat round floor ringed by steep walls",
            Template::Obby => "Start and finish platforms with stepping pads over water",
            Template::OpenWorld => "Rolling forest hills over the whole map",
        }
    }

    /// Base heights (relative studs) at world (x, z) for a footprint centred on (cx, cz) with half size (hx, hz).
    fn base(self, x: f32, z: f32, c: [f32; 2], half: [f32; 2]) -> f32 {
        let (u, v) = ((x - c[0]) / half[0].max(1.0), (z - c[1]) / half[1].max(1.0));
        let smooth = |t: f32| {
            let t = t.clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        };
        match self {
            // A dome that drops below sea level toward the edges.
            Template::Island => 60.0 * (1.0 - (u * u + v * v)) - 25.0,
            // Floor at 0 within 55 % of the half size, a wall rising 40 studs over the next 15 %.
            Template::Arena => 40.0 * smooth((u.hypot(v) - 0.55) / 0.15),
            // Low ground at 0 under 2 studs of water; 12-stud start/finish plateaus at the X ends; 8 pads between.
            Template::Obby => {
                if u.abs() > 0.8 {
                    12.0
                } else {
                    let k = ((u + 0.8) / 1.6 * 9.0).round(); // pad centres at k = 1..=8
                    let pu = -0.8 + k * 1.6 / 9.0;
                    let pad = (1..=8).contains(&(k as i32)) && (u - pu).abs() < 0.05 && v.abs() < 0.08;
                    if pad { 12.0 } else { 0.0 }
                }
            }
            Template::OpenWorld => 0.0,
        }
    }

    /// Builds the template's document on `spec`.
    pub fn build(self, spec: TerrainSpec, ed: crate::Edition, seed: u32) -> Result<Document, crate::Locked> {
        let (fw, fl) = spec.footprint();
        let (c, half) = ([spec.origin[0] + fw * 0.5, spec.origin[2] + fl * 0.5], [fw * 0.5, fl * 0.5]);
        let mut h = Vec::with_capacity(spec.sample_count());
        for j in 0..spec.rows {
            for i in 0..spec.columns {
                let (x, z) = spec.sample_xz(i, j);
                h.push(self.base(x, z, c, half));
            }
        }
        let base = Heightfield::from_raw(spec, h).expect("template heights match the spec");
        let mut doc = Document::from_base(&base);
        let preset = |name: &str| crate::presets::terrain_presets().into_iter().find(|p| p.name == name).expect("built-in preset");
        match self {
            Template::Island => {
                preset("Islands").apply(&mut doc, ed, &base, seed)?;
            }
            Template::OpenWorld => {
                preset("Forest").apply(&mut doc, ed, &base, seed)?;
            }
            Template::Arena => {
                doc.material_rules = vec![MaterialRule { min_slope_deg: 35.0, ..MaterialRule::new(Material::Rock) }];
                doc.default_material = Material::Grass;
            }
            Template::Obby => {
                doc.material_rules = vec![MaterialRule { max_elevation: 4.0, ..MaterialRule::new(Material::Sand) }, MaterialRule { min_slope_deg: 50.0, ..MaterialRule::new(Material::Slate) }];
                doc.default_material = Material::Grass;
                doc.water_level = Some(2.0);
            }
        }
        Ok(doc)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templates_build_their_shapes() {
        let s = TerrainSpec::from_footprint(512.0, 512.0, 4.0).unwrap();
        for t in Template::ALL {
            let d = t.build(s, crate::Edition::Free, 3).unwrap_or_else(|e| panic!("{t:?}: {e:?}"));
            let c = d.composite();
            let (cx, cz) = (s.columns / 2, s.rows / 2);
            match t {
                Template::Island => assert!(c.get(cx, cz) > d.water_level.unwrap() && c.get(0, 0) < d.water_level.unwrap(), "land in the middle, sea at the corner"),
                Template::Arena => assert!(c.get(cx, cz) == 0.0 && c.get(0, cz) == 40.0, "floor and wall"),
                Template::Obby => {
                    assert_eq!((c.get(2, cz), c.get(s.columns - 3, cz), d.water_level), (12.0, 12.0, Some(2.0)), "start/finish plateaus over water");
                    assert!((0..s.columns).filter(|&i| c.get(i, cz) == 12.0).count() > 2 * 26, "pads between the plateaus");
                }
                Template::OpenWorld => assert!(d.layers.len() == 2 && !d.material_rules.is_empty()),
            }
        }
    }
}
