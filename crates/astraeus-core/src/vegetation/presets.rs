//! Starting points for the six QA fixture scenes, seasonal flower sets and mesh grass clumps.
//! Presets are ordinary layers: every value stays editable. Asset ids are left empty, so
//! WorldForger uses placeholder parts until the user assigns Roblox assets.
//!
//! Native Roblox grass is not a vegetation layer: it grows only on the `Grass` terrain material
//! (global `Terrain.Decoration`), so presets that want native grass rely on material rules.

use super::*;

/// The six QA fixture scenes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scene {
    Meadow,
    FlowerField,
    RiverbankReeds,
    AlpineSparse,
    ForestGroundCover,
    RoadBuildingExclusion,
}

impl Scene {
    pub const ALL: [Scene; 6] = [Scene::Meadow, Scene::FlowerField, Scene::RiverbankReeds, Scene::AlpineSparse, Scene::ForestGroundCover, Scene::RoadBuildingExclusion];
    pub fn label(self) -> &'static str {
        match self {
            Scene::Meadow => "Meadow",
            Scene::FlowerField => "Mixed flower field",
            Scene::RiverbankReeds => "Riverbank reeds",
            Scene::AlpineSparse => "Alpine sparse",
            Scene::ForestGroundCover => "Dense forest ground cover",
            Scene::RoadBuildingExclusion => "Road / building exclusion",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Season {
    Spring,
    Summer,
    Autumn,
}

impl Season {
    pub const ALL: [Season; 3] = [Season::Spring, Season::Summer, Season::Autumn];
    pub fn label(self) -> &'static str {
        match self {
            Season::Spring => "Spring",
            Season::Summer => "Summer",
            Season::Autumn => "Autumn",
        }
    }
}

/// Mesh grass clump kinds (instances, not native grass).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GrassClump {
    Tall,
    Dry,
    Meadow,
    Marsh,
    Reeds,
    Alpine,
}

impl GrassClump {
    pub const ALL: [GrassClump; 6] = [GrassClump::Tall, GrassClump::Dry, GrassClump::Meadow, GrassClump::Marsh, GrassClump::Reeds, GrassClump::Alpine];
    pub fn label(self) -> &'static str {
        match self {
            GrassClump::Tall => "Tall grass",
            GrassClump::Dry => "Dry grass",
            GrassClump::Meadow => "Meadow grass",
            GrassClump::Marsh => "Marsh grass",
            GrassClump::Reeds => "Reeds",
            GrassClump::Alpine => "Alpine grass",
        }
    }
    pub fn species(self) -> Species {
        let (scale, size, color) = match self {
            GrassClump::Tall => ([0.8, 1.4], [1.5, 3.5, 1.5], [0.36, 0.52, 0.22]),
            GrassClump::Dry => ([0.7, 1.2], [1.4, 2.2, 1.4], [0.72, 0.64, 0.38]),
            GrassClump::Meadow => ([0.7, 1.3], [1.2, 1.8, 1.2], [0.40, 0.60, 0.25]),
            GrassClump::Marsh => ([0.8, 1.3], [1.5, 2.6, 1.5], [0.33, 0.45, 0.25]),
            GrassClump::Reeds => ([0.9, 1.5], [1.0, 5.0, 1.0], [0.48, 0.55, 0.30]),
            GrassClump::Alpine => ([0.5, 0.9], [1.0, 1.0, 1.0], [0.45, 0.55, 0.32]),
        };
        let mut s = Species::new(self.label(), 1.0, scale, size, color);
        s.category = Some(Category::Clump);
        s
    }
}

/// Weighted flower species with seasonal colours.
pub fn flowers(season: Season) -> Vec<Species> {
    let set: &[(&str, f64, [f64; 3])] = match season {
        Season::Spring => &[("Daisy", 4.0, [0.95, 0.95, 0.9]), ("Buttercup", 3.0, [0.98, 0.85, 0.2]), ("Bluebell", 2.0, [0.4, 0.45, 0.85]), ("Primrose", 1.0, [0.95, 0.9, 0.55])],
        Season::Summer => &[("Poppy", 3.0, [0.85, 0.15, 0.12]), ("Cornflower", 3.0, [0.25, 0.4, 0.9]), ("Daisy", 2.0, [0.95, 0.95, 0.9]), ("Lavender", 2.0, [0.6, 0.45, 0.8])],
        Season::Autumn => &[("Heather", 4.0, [0.65, 0.35, 0.6]), ("Tansy", 2.0, [0.9, 0.7, 0.15]), ("Aster", 2.0, [0.55, 0.45, 0.85]), ("Dry seed head", 2.0, [0.7, 0.6, 0.45])],
    };
    set.iter().map(|(n, w, c)| Species::new(n, *w, [0.6, 1.1], [0.8, 1.4, 0.8], *c)).collect()
}

fn layer(name: &str, seed: u32, method: Method, density: f64, spacing: f64, species: Vec<Species>) -> VegetationLayer {
    let mut l = VegetationLayer::new(name, seed);
    l.placement.method = method;
    l.placement.density = density;
    l.placement.min_spacing = spacing;
    l.species = species;
    l
}

fn avoid_roads(l: &mut VegetationLayer, min: f64) {
    for target in ["road", "path"] {
        l.rules.distance.push(DistanceRule { target: target.into(), splines: None, measure: Measure::Edge, min: Some(min), max: None, fade: 3.0 });
    }
}

fn hero(name: &str, w: f64, scale: [f64; 2], size: [f64; 3], color: [f64; 3]) -> Species {
    let mut s = Species::new(name, w, scale, size, color);
    s.category = Some(Category::Hero);
    s
}

/// Layers for a scene, and the mask payload ids they need (created empty if absent).
pub fn scene(sc: Scene, seed: u32) -> (Vec<VegetationLayer>, Vec<&'static str>) {
    let grassy = || MaterialFilter { allow: vec!["Grass".into(), "LeafyGrass".into(), "Ground".into()], deny: vec![] };
    match sc {
        Scene::Meadow => {
            let mut g = layer("Meadow grass clumps", seed, Method::Material, 25.0, 1.5, vec![GrassClump::Meadow.species(), GrassClump::Tall.species()]);
            g.species[1].weight = 0.3;
            g.rules.materials = grassy();
            g.rules.slope_deg = [Some(0.0), Some(30.0)];
            g.budget = 60_000;
            avoid_roads(&mut g, 1.0);
            let mut f = layer("Meadow flowers", seed.wrapping_add(1), Method::Patches, 8.0, 1.5, flowers(Season::Summer));
            f.placement.patches = Patches { size: 96.0, coverage: 0.45, softness: 0.25 };
            f.rules.materials = grassy();
            f.rules.slope_deg = [Some(0.0), Some(25.0)];
            f.priority = 1;
            avoid_roads(&mut f, 2.0);
            (vec![g, f], vec![])
        }
        Scene::FlowerField => {
            let mut f = layer("Flower field", seed, Method::Patches, 20.0, 1.0, flowers(Season::Summer));
            f.placement.patches = Patches { size: 64.0, coverage: 0.6, softness: 0.3 };
            f.color.variation = 0.2;
            f.rules.materials = grassy();
            f.rules.slope_deg = [Some(0.0), Some(22.0)];
            f.budget = 80_000;
            avoid_roads(&mut f, 2.0);
            let mut h = layer("Hero flowers by paths", seed.wrapping_add(1), Method::AlongSpline, 0.6, 6.0, vec![hero("Tall foxglove", 1.0, [0.9, 1.3], [1.0, 3.0, 1.0], [0.8, 0.4, 0.7])]);
            h.category = Category::Hero;
            h.placement.along_spline = AlongSpline { kinds: vec!["path".into(), "road".into()], splines: None, offset: [0.5, 3.0], sides: Sides::Both };
            h.rules.slope_deg = [Some(0.0), Some(25.0)];
            h.priority = -1;
            f.rules.avoid_layers.push(AvoidLayer { layer: h.uuid.clone(), distance: 1.5 });
            (vec![h, f], vec![])
        }
        Scene::RiverbankReeds => {
            let mut r = layer("Riverbank reeds", seed, Method::Riverbank, 40.0, 0.8, vec![GrassClump::Reeds.species(), GrassClump::Marsh.species()]);
            r.placement.along_spline = AlongSpline { kinds: vec!["river".into(), "stream".into()], splines: None, offset: [0.0, 6.0], sides: Sides::Both };
            r.rules.slope_deg = [Some(0.0), Some(30.0)];
            r.transform.lean_deg = [0.0, 10.0];
            r.budget = 60_000;
            let mut m = layer("Lake shore marsh grass", seed.wrapping_add(1), Method::Shoreline, 20.0, 1.0, vec![GrassClump::Marsh.species()]);
            m.placement.shoreline = Shoreline { band: 8.0, max_above: 2.0 };
            m.priority = 1;
            m.rules.avoid_layers.push(AvoidLayer { layer: r.uuid.clone(), distance: 1.0 });
            (vec![r, m], vec![])
        }
        Scene::AlpineSparse => {
            let mut p = layer("Dwarf pines", seed, Method::Poisson, 0.25, 14.0, vec![hero("Dwarf pine", 2.0, [0.7, 1.1], [3.0, 6.0, 3.0], [0.2, 0.35, 0.22]), hero("Boulder", 1.0, [0.6, 1.6], [4.0, 3.0, 4.0], [0.5, 0.5, 0.5])]);
            p.category = Category::Hero;
            p.rules.slope_deg = [Some(0.0), Some(38.0)];
            p.rules.materials = MaterialFilter { allow: vec![], deny: vec!["Snow".into(), "Glacier".into(), "Ice".into()] };
            let mut g = layer("Alpine grass tufts", seed.wrapping_add(1), Method::Clusters, 4.0, 1.0, vec![GrassClump::Alpine.species()]);
            g.placement.clusters = Clusters { radius: 6.0, size: 8.0 };
            g.rules.slope_deg = [Some(0.0), Some(40.0)];
            g.rules.materials = MaterialFilter { allow: vec!["Grass".into(), "Ground".into(), "Rock".into(), "Slate".into()], deny: vec![] };
            g.priority = 1;
            g.rules.avoid_layers.push(AvoidLayer { layer: p.uuid.clone(), distance: 2.0 });
            (vec![p, g], vec![])
        }
        Scene::ForestGroundCover => {
            let mut t = layer("Forest trees", seed, Method::Mask, 1.5, 7.0, vec![hero("Oak", 2.0, [0.8, 1.3], [6.0, 18.0, 6.0], [0.25, 0.4, 0.18]), hero("Birch", 1.0, [0.8, 1.2], [4.0, 16.0, 4.0], [0.4, 0.55, 0.25])]);
            t.category = Category::Hero;
            t.rules.masks.require.push(MaskRef { payload: "mask.forest".into(), threshold: 0.5 });
            t.rules.slope_deg = [Some(0.0), Some(35.0)];
            avoid_roads(&mut t, 4.0);
            let mut f = layer("Ferns and undergrowth", seed.wrapping_add(1), Method::Clusters, 35.0, 1.0, vec![Species::new("Fern", 3.0, [0.7, 1.2], [1.6, 1.4, 1.6], [0.25, 0.5, 0.2]), Species::new("Bush", 1.0, [0.8, 1.3], [2.5, 2.0, 2.5], [0.22, 0.4, 0.18])]);
            f.placement.clusters = Clusters { radius: 10.0, size: 12.0 };
            f.rules.masks.require.push(MaskRef { payload: "mask.forest".into(), threshold: 0.3 });
            f.rules.slope_deg = [Some(0.0), Some(35.0)];
            f.rules.avoid_layers.push(AvoidLayer { layer: t.uuid.clone(), distance: 2.5 });
            f.priority = 1;
            f.budget = 100_000;
            avoid_roads(&mut f, 1.0);
            (vec![t, f], vec!["mask.forest"])
        }
        Scene::RoadBuildingExclusion => {
            let mut s = layer("Roadside scrub", seed, Method::Poisson, 10.0, 2.0, vec![GrassClump::Tall.species(), Species::new("Shrub", 1.0, [0.8, 1.4], [2.5, 2.0, 2.5], [0.3, 0.42, 0.2])]);
            s.rules.distance.push(DistanceRule { target: "road".into(), splines: None, measure: Measure::Edge, min: Some(3.0), max: Some(40.0), fade: 4.0 });
            s.rules.masks.exclude.push(MaskRef { payload: "mask.buildings".into(), threshold: 0.5 });
            s.rules.slope_deg = [Some(0.0), Some(30.0)];
            (vec![s], vec!["mask.buildings"])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_are_valid() {
        for sc in Scene::ALL {
            let (mut ls, _) = scene(sc, 42);
            for l in &mut ls {
                l.normalize();
                l.validate().unwrap_or_else(|e| panic!("{}: {e}", sc.label()));
            }
            validate_package(&ls).unwrap();
            for (i, l) in ls.iter().enumerate() {
                for a in &l.rules.avoid_layers {
                    let o = ls.iter().find(|o| o.uuid == a.layer).expect("avoid target in scene");
                    assert!((o.priority, o.uuid.as_bytes()) < (l.priority, l.uuid.as_bytes()), "{} layer {i} avoids a later layer", sc.label());
                }
            }
        }
    }
}
