//! The editable terrain document: a stable base raster, a nondestructive layer
//! stack, spline modifiers, masks, materials and supporting-mesh references.
//!
//! # Composition (evaluated per sample, deterministic)
//! ```text
//! h  = base
//! for each visible layer L, bottom to top:
//!     c = L.opacity · L.mask            (mask = 1 where the layer has none)
//!     Add:        h += c · d
//!     RaiseOnly:  h += c · max(d, 0)
//!     LowerOnly:  h += c · min(d, 0)
//! for each enabled spline S, in list order:  h = S(h)   (see spline.rs)
//! h = clamp(h, ±MAX_ABS_COORD)
//! ```
//!
//! # Edit weight (sculpting and procedural results)
//! Every requested height change Δ at a sample is scaled by
//! `edit_weight = selection_term · (1 − protection)`, where
//! `selection_term` is the selection value when a selection is active and 1
//! otherwise. The scaled change is written into the target layer's delta as
//! `Δ · edit_weight / opacity`. Protection 1 therefore leaves the sample's
//! inputs untouched, so the composite is bit-identical.

use serde::{Deserialize, Serialize};

use crate::erosion::{HydraulicParams, ThermalParams};
use crate::heightfield::{Heightfield, MAX_ABS_COORD, Rect, TerrainSpec};
use crate::material::{self, Material, MaterialRule, NO_OVERRIDE};
use crate::noise::NoiseParams;
use crate::spline::{Sample, Spline};
use crate::tiles::TiledRaster;
use crate::water::{Lake, OceanCoverage, RobloxSettings, Waterfall};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BlendMode {
    Add,
    RaiseOnly,
    LowerOnly,
}

impl BlendMode {
    pub const ALL: [BlendMode; 3] = [BlendMode::Add, BlendMode::RaiseOnly, BlendMode::LowerOnly];
    pub fn label(self) -> &'static str {
        match self {
            BlendMode::Add => "Add",
            BlendMode::RaiseOnly => "Raise only",
            BlendMode::LowerOnly => "Lower only",
        }
    }
    #[inline]
    fn apply(self, d: f32) -> f32 {
        match self {
            BlendMode::Add => d,
            BlendMode::RaiseOnly => d.max(0.0),
            BlendMode::LowerOnly => d.min(0.0),
        }
    }
}

/// How a layer's content was produced; procedural sources keep their parameters
/// so the layer can be regenerated.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum LayerSource {
    Sculpt,
    Noise { params: NoiseParams, scoped_to_selection: bool },
    Thermal { params: ThermalParams },
    Hydraulic { params: HydraulicParams },
    Merged,
    /// Created by heightmap import; see `Document::imports`.
    Imported { import_id: u64 },
}

impl LayerSource {
    pub fn describe(&self) -> String {
        match self {
            LayerSource::Sculpt => "Sculpt layer".into(),
            LayerSource::Noise { params: p, .. } => format!(
                "Noise · seed {} · {} studs · ±{} studs · {} octaves{}",
                p.seed,
                p.feature_size,
                p.amplitude,
                p.octaves,
                if p.ridged { " · ridged" } else { "" }
            ),
            LayerSource::Thermal { params: p } => {
                format!("Thermal erosion · {} iterations · talus {}° · strength {}", p.iterations, p.talus_deg, p.strength)
            }
            LayerSource::Hydraulic { params: p } => format!("Hydraulic erosion · seed {} · {} droplets", p.seed, p.droplets),
            LayerSource::Merged => "Merged layers".into(),
            LayerSource::Imported { import_id } => format!("Imported heightmap (record {import_id})"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Layer {
    pub id: u64,
    pub name: String,
    pub visible: bool,
    pub opacity: f32,
    pub mode: BlendMode,
    pub delta: TiledRaster<f32>,
    pub mask: Option<TiledRaster<f32>>,
    pub source: LayerSource,
}

/// Provenance of one heightmap import, kept so it can be reproduced.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImportRecord {
    pub id: u64,
    pub source_path: String,
    pub file_name: String,
    pub file_bytes: u64,
    pub file_crc32: u32,
    pub format: String,
    pub sample_type: String,
    pub source_size: [u32; 2],
    /// "new project", "base terrain" or "layer <id>".
    pub target: String,
    /// The full import settings, serialised as JSON by the importer.
    pub settings_json: String,
    pub summary: String,
    /// Where the elevation data comes from and its licence (F128), typed by the user; empty = not given.
    #[serde(default)]
    pub licence: String,
}

pub use crate::objects::MeshObject;

#[derive(Clone, Debug)]
pub struct Document {
    pub spec: TerrainSpec,
    pub base: TiledRaster<f32>,
    pub layers: Vec<Layer>,
    pub active_layer: u64,
    pub splines: Vec<Spline>,
    pub protect: TiledRaster<f32>,
    pub selection: TiledRaster<f32>,
    pub selection_active: bool,
    pub material_paint: TiledRaster<u8>,
    pub material_rules: Vec<MaterialRule>,
    pub default_material: Material,
    pub meshes: Vec<MeshObject>,
    /// Ocean level relative to the datum (`water.level`), and how far it reaches.
    pub water_level: Option<f32>,
    pub ocean_coverage: OceanCoverage,
    pub lakes: Vec<Lake>,
    pub waterfalls: Vec<Waterfall>,
    /// `roblox.terrain_settings` (written only when set).
    pub roblox_settings: Option<RobloxSettings>,
    pub next_id: u64,
    /// Stable identity used by exports (Worldforger packages, generated Luau).
    pub project_id: String,
    /// Incremented on every Worldforger package export.
    pub export_revision: u64,
    pub imports: Vec<ImportRecord>,
    // [wave2:B] begin vegetation layers and their masks (payload id `mask.<id>` → u8 raster)
    pub vegetation: Vec<crate::vegetation::VegetationLayer>,
    pub veg_masks: std::collections::BTreeMap<String, TiledRaster<u8>>,
    // [wave2:B] end
    /// Gameplay markers (F5, Pro; project format 6).
    pub markers: Vec<crate::markers::Marker>,
    /// Saved masks (F24; project format 6).
    pub named_masks: Vec<NamedMask>,
    /// Height gradient (F71; project format 6): sorted stops used after the rules, before the default material.
    pub material_gradient: Vec<material::GradientStop>,
    /// Snow line (F72; project format 6).
    pub snow_line: Option<material::SnowLine>,
    /// Tree line (F72; project format 6): plant layers whose maximum elevation equals it follow it.
    pub tree_line: Option<f32>,
    /// Saved camera views (F117; project format 6).
    pub camera_bookmarks: Vec<CameraBookmark>,
    /// Project notes and tags (F124; project format 6).
    pub notes: String,
    pub tags: Vec<String>,
    /// Flythrough camera path keys (F119; project format 6) and its duration in seconds.
    pub flythrough: Vec<CameraBookmark>,
    pub flythrough_seconds: f32,
}

/// Flythrough (F119): the camera at `t` in 0..=1 along `keys` (evenly timed). Target and distance follow a
/// Catmull-Rom curve through the keys (ends clamped); yaw turns the short way; pitch is interpolated linearly.
pub fn flythrough_at(keys: &[CameraBookmark], t: f32) -> Option<CameraBookmark> {
    let n = keys.len();
    let first = keys.first()?;
    if n == 1 {
        return Some(first.clone());
    }
    let x = t.clamp(0.0, 1.0) * (n - 1) as f32;
    let k = (x.floor() as usize).min(n - 2);
    let u = x - k as f32;
    let at = |i: isize| &keys[i.clamp(0, n as isize - 1) as usize];
    let (p0, p1, p2, p3) = (at(k as isize - 1), at(k as isize), at(k as isize + 1), at(k as isize + 2));
    let cr = |a: f32, b: f32, c: f32, d: f32| 0.5 * (2.0 * b + (-a + c) * u + (2.0 * a - 5.0 * b + 4.0 * c - d) * u * u + (-a + 3.0 * b - 3.0 * c + d) * u * u * u);
    let target = [0, 1, 2].map(|i| cr(p0.target[i], p1.target[i], p2.target[i], p3.target[i]));
    let tau = std::f32::consts::TAU;
    let dyaw = (p2.yaw - p1.yaw + std::f32::consts::PI).rem_euclid(tau) - std::f32::consts::PI;
    Some(CameraBookmark {
        name: String::new(),
        target,
        yaw: p1.yaw + dyaw * u,
        pitch: p1.pitch + (p2.pitch - p1.pitch) * u,
        distance: cr(p0.distance, p1.distance, p2.distance, p3.distance).max(0.5),
        ortho: p1.ortho,
    })
}

/// A saved camera view (F117): orbit target (world), yaw and pitch (radians), distance and projection.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CameraBookmark {
    pub name: String,
    pub target: [f32; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
    pub ortho: bool,
}

/// Notes are at most this many characters, tags at most [`MAX_TAGS`] of [`MAX_TAG_CHARS`] each (F124).
pub const MAX_NOTES_CHARS: usize = 20_000;
pub const MAX_TAGS: usize = 32;
pub const MAX_TAG_CHARS: usize = 40;

/// Cleans tags (F124): trimmed, no control characters, non-empty, at most 40 characters, no duplicates
/// (case-insensitive), at most 32.
pub fn clean_tags(tags: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for t in tags {
        let t: String = t.chars().filter(|c| !c.is_control()).collect::<String>().trim().chars().take(MAX_TAG_CHARS).collect();
        if !t.is_empty() && !out.iter().any(|o| o.eq_ignore_ascii_case(&t)) && out.len() < MAX_TAGS {
            out.push(t);
        }
    }
    out
}

/// Most camera bookmarks in a project.
pub const MAX_CAMERA_BOOKMARKS: usize = 64;

impl CameraBookmark {
    /// Finite values within the camera's limits; names cleaned to at most 80 characters.
    pub fn sanitized(mut self) -> Option<Self> {
        let ok = |v: f32| v.is_finite() && v.abs() <= MAX_ABS_COORD;
        if !(self.target.iter().all(|v| ok(*v)) && ok(self.yaw) && self.pitch.is_finite() && self.distance.is_finite()) {
            return None;
        }
        self.pitch = self.pitch.clamp(-1.4, 1.57);
        self.distance = self.distance.clamp(0.5, 200_000.0);
        self.name = self.name.chars().filter(|c| !c.is_control()).take(80).collect();
        Some(self)
    }
}

#[derive(Debug, PartialEq)]
pub enum EditError {
    NoActiveLayer,
    LayerHidden,
    LayerTransparent,
}

impl std::fmt::Display for EditError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            EditError::NoActiveLayer => "No active layer. Add or select a layer to sculpt.",
            EditError::LayerHidden => "The active layer is hidden. Show it before editing so changes stay visible.",
            EditError::LayerTransparent => "The active layer's opacity is below 1%; edits would have no visible effect.",
        })
    }
}

impl Document {
    /// New document whose base is `base` and with one empty sculpt layer.
    pub fn from_base(base: &Heightfield) -> Self {
        let spec = *base.spec();
        let (c, r) = (spec.columns, spec.rows);
        let mut d = Self {
            spec,
            base: TiledRaster::from_slice(c, r, base.heights()),
            layers: vec![],
            active_layer: 0,
            splines: vec![],
            protect: TiledRaster::new(c, r, 0.0),
            selection: TiledRaster::new(c, r, 0.0),
            selection_active: false,
            material_paint: TiledRaster::new(c, r, NO_OVERRIDE),
            material_rules: vec![],
            default_material: Material::Grass,
            meshes: vec![],
            water_level: None,
            ocean_coverage: OceanCoverage::Mask,
            lakes: vec![],
            waterfalls: vec![],
            roblox_settings: None,
            next_id: 1,
            project_id: new_project_id(),
            export_revision: 0,
            imports: vec![],
            // [wave2:B] begin
            vegetation: vec![],
            veg_masks: Default::default(),
            // [wave2:B] end
            markers: vec![],
            named_masks: vec![],
            material_gradient: vec![],
            snow_line: None,
            tree_line: None,
            camera_bookmarks: vec![],
            flythrough: vec![],
            flythrough_seconds: 10.0,
            notes: String::new(),
            tags: vec![],
        };
        let id = d.add_layer("Sculpt", LayerSource::Sculpt, None);
        d.active_layer = id;
        d
    }

    pub fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    /// Adds an empty layer above the active one (or on top) and returns its id.
    pub fn add_layer(&mut self, name: &str, source: LayerSource, above: Option<u64>) -> u64 {
        let id = self.alloc_id();
        let (c, r) = (self.spec.columns, self.spec.rows);
        let layer = Layer {
            id,
            name: name.into(),
            visible: true,
            opacity: 1.0,
            mode: BlendMode::Add,
            delta: TiledRaster::new(c, r, 0.0),
            mask: None,
            source,
        };
        let pos = above.and_then(|a| self.layer_index(a)).map_or(self.layers.len(), |i| i + 1);
        self.layers.insert(pos, layer);
        id
    }

    /// A layer the user asked for (Add, Duplicate, import, operation preview): refused past the edition's limit.
    pub fn add_user_layer(&mut self, ed: crate::Edition, name: &str, source: LayerSource, above: Option<u64>) -> Result<u64, crate::Locked> {
        ed.check_layers(self.layers.len() + 1)?;
        Ok(self.add_layer(name, source, above))
    }

    /// Inserts a copy of a layer at `index`, within the edition's layer limit.
    pub fn insert_user_layer(&mut self, ed: crate::Edition, index: usize, layer: Layer) -> Result<(), crate::Locked> {
        ed.check_layers(self.layers.len() + 1)?;
        self.layers.insert(index, layer);
        Ok(())
    }

    /// A new spline (drawn or duplicated): refused past the edition's limit.
    pub fn add_spline(&mut self, ed: crate::Edition, spline: Spline) -> Result<(), crate::Locked> {
        ed.check_splines(self.splines.len() + 1)?;
        self.splines.push(spline);
        Ok(())
    }

    pub fn layer_index(&self, id: u64) -> Option<usize> {
        self.layers.iter().position(|l| l.id == id)
    }
    pub fn layer(&self, id: u64) -> Option<&Layer> {
        self.layers.iter().find(|l| l.id == id)
    }
    pub fn layer_mut(&mut self, id: u64) -> Option<&mut Layer> {
        self.layers.iter_mut().find(|l| l.id == id)
    }

    /// Checks that `id` can receive edits.
    pub fn editable_layer(&self, id: u64) -> Result<&Layer, EditError> {
        let l = self.layer(id).ok_or(EditError::NoActiveLayer)?;
        if !l.visible {
            return Err(EditError::LayerHidden);
        }
        if l.opacity < 0.01 {
            return Err(EditError::LayerTransparent);
        }
        Ok(l)
    }

    /// Merges `upper` into the layer directly below it. The composite is unchanged.
    pub fn merge_down(&mut self, upper: u64) -> Result<(), String> {
        let i = self.layer_index(upper).ok_or("layer not found")?;
        if i == 0 {
            return Err("the bottom layer has nothing below it; use Bake to base instead".into());
        }
        let (lo, hi) = (&self.layers[i - 1], &self.layers[i]);
        if lo.mode != BlendMode::Add || lo.mask.is_some() || lo.opacity < 0.01 || !lo.visible {
            return Err("merge target must be a visible Add layer without a mask; bake to base instead".into());
        }
        let hi = hi.clone();
        let lo_op = lo.opacity;
        let full = self.spec.full_rect();
        let lo = &mut self.layers[i - 1];
        lo.delta.update_rect(full, |x, z, d| {
            if hi.visible {
                let m = hi.mask.as_ref().map_or(1.0, |m| m.get(x, z));
                *d += hi.opacity * m * hi.mode.apply(hi.delta.get(x, z)) / lo_op;
            }
        });
        lo.source = LayerSource::Merged;
        self.layers.remove(i);
        if self.active_layer == upper {
            self.active_layer = self.layers[i - 1].id;
        }
        Ok(())
    }

    /// Bakes every visible layer into the base and removes all layers (splines stay editable).
    pub fn bake_layers_to_base(&mut self) {
        let full = self.spec.full_rect();
        let mut h = Heightfield::flat(self.spec, 0.0).expect("spec valid");
        self.evaluate_layers_only(full, &mut h);
        self.base = TiledRaster::from_slice(self.spec.columns, self.spec.rows, h.heights());
        self.layers.clear();
        let id = self.add_layer("Sculpt", LayerSource::Sculpt, None);
        self.active_layer = id;
    }

    fn evaluate_layers_only(&self, rect: Rect, out: &mut Heightfield) {
        let mut buf = Vec::new();
        self.compose_layers(rect, &mut buf);
        for v in &mut buf {
            *v = v.clamp(-MAX_ABS_COORD, MAX_ABS_COORD);
        }
        out.write_rect(rect, &buf);
    }

    fn compose_layers(&self, rect: Rect, buf: &mut Vec<f32>) {
        buf.clear();
        self.base.read_rect_into(rect, buf);
        let mut tmp = Vec::new();
        let mut mask = Vec::new();
        for l in &self.layers {
            if !l.visible || l.opacity == 0.0 {
                continue;
            }
            tmp.clear();
            l.delta.read_rect_into(rect, &mut tmp);
            match &l.mask {
                Some(m) => {
                    mask.clear();
                    m.read_rect_into(rect, &mut mask);
                    for ((h, d), m) in buf.iter_mut().zip(&tmp).zip(&mask) {
                        *h += l.opacity * m * l.mode.apply(*d);
                    }
                }
                None => {
                    for (h, d) in buf.iter_mut().zip(&tmp) {
                        *h += l.opacity * l.mode.apply(*d);
                    }
                }
            }
        }
    }

    /// Recomputes the composite for `rect` (layers, then splines). Large regions
    /// are split into row bands evaluated in parallel; the result is identical.
    pub fn evaluate(&self, rect: Rect, out: &mut Heightfield, polylines: &[(u64, Vec<Sample>)]) {
        let rect = rect.intersect(self.spec.full_rect());
        if rect.is_empty() {
            return;
        }
        for (b, v) in par_bands(rect, |b| self.evaluate_values(b, polylines)) {
            out.write_rect(b, &v);
        }
    }

    fn evaluate_values(&self, rect: Rect, polylines: &[(u64, Vec<Sample>)]) -> Vec<f32> {
        let mut buf = Vec::new();
        self.compose_layers(rect, &mut buf);
        let mut prot: Option<Vec<f32>> = None;
        for s in &self.splines {
            if !s.enabled {
                continue;
            }
            let Some(b) = s.bounds(&self.spec) else { continue };
            if b.intersect(rect).is_empty() {
                continue;
            }
            let p = prot.get_or_insert_with(|| self.protect.read_rect(rect));
            match polylines.iter().find(|(id, _)| *id == s.id) {
                Some((_, pl)) => s.apply(&self.spec, rect, &mut buf, p, pl),
                None => s.apply(&self.spec, rect, &mut buf, p, &s.polyline()),
            }
        }
        for v in &mut buf {
            *v = if v.is_finite() { v.clamp(-MAX_ABS_COORD, MAX_ABS_COORD) } else { 0.0 };
        }
        buf
    }

    /// The composite before spline modifiers (layers only), clamped like the full composite.
    pub fn composite_base(&self) -> Heightfield {
        let mut h = Heightfield::flat(self.spec, 0.0).expect("spec valid");
        self.evaluate_layers_only(self.spec.full_rect(), &mut h);
        h
    }

    /// Full composite.
    pub fn composite(&self) -> Heightfield {
        let mut h = Heightfield::flat(self.spec, 0.0).expect("spec valid");
        self.evaluate(self.spec.full_rect(), &mut h, &[]);
        h
    }

    /// Edit weight per sample of `rect` (see module docs).
    pub fn edit_weights(&self, rect: Rect) -> Vec<f32> {
        let mut w = self.protect.read_rect(rect);
        for v in &mut w {
            *v = 1.0 - v.clamp(0.0, 1.0);
        }
        if self.selection_active {
            for (v, s) in w.iter_mut().zip(self.selection.read_rect(rect)) {
                *v *= s.clamp(0.0, 1.0);
            }
        }
        w
    }

    /// Adds requested composite changes `change` (row-major over `rect`) to layer `id`,
    /// applying the edit weight. Returns whether anything changed.
    pub fn apply_height_change(&mut self, id: u64, rect: Rect, change: &[f32]) -> Result<bool, EditError> {
        let op = self.editable_layer(id)?.opacity;
        let w = self.edit_weights(rect);
        let rw = rect.width();
        let mut any = false;
        let layer = self.layer_mut(id).expect("checked");
        layer.delta.update_rect(rect, |i, j, d| {
            let k = ((j - rect.y0) * rw + (i - rect.x0)) as usize;
            let c = change[k] * w[k];
            if c != 0.0 && c.is_finite() {
                *d = (*d + c / op).clamp(-MAX_ABS_COORD, MAX_ABS_COORD);
                any = true;
            }
        });
        Ok(any)
    }

    /// Crop and stitch (F122): this document on a grid of `cols × rows` samples where its own samples start at
    /// (dx, dy) and the origin is moved so world positions stay; new samples are `fill` (heights 0, masks 0,
    /// materials none). Samples outside the new grid are dropped. Lake limits move with the grid.
    fn regrid(&self, cols: u32, rows: u32, dx: i64, dy: i64) -> Result<Document, String> {
        let mut ns = self.spec;
        (ns.columns, ns.rows) = (cols, rows);
        ns.origin = [self.spec.origin[0] - dx as f32 * self.spec.spacing, self.spec.origin[1], self.spec.origin[2] - dy as f32 * self.spec.spacing];
        if !(2..=crate::heightfield::MAX_SAMPLES_PER_AXIS).contains(&cols) || !(2..=crate::heightfield::MAX_SAMPLES_PER_AXIS).contains(&rows) {
            return Err(format!("{cols} × {rows} samples is outside 2–{} per axis", crate::heightfield::MAX_SAMPLES_PER_AXIS));
        }
        let oc = self.spec.columns as i64;
        #[allow(clippy::too_many_arguments)]
        fn place<T: Copy + PartialEq>(v: &[T], oc: i64, or: i64, cols: u32, rows: u32, dx: i64, dy: i64, fill: T) -> TiledRaster<T> {
            let mut out = vec![fill; cols as usize * rows as usize];
            for j in 0..rows as i64 {
                let sj = j - dy;
                if !(0..or).contains(&sj) {
                    continue;
                }
                for i in 0..cols as i64 {
                    let si = i - dx;
                    if (0..oc).contains(&si) {
                        out[(j * cols as i64 + i) as usize] = v[(sj * oc + si) as usize];
                    }
                }
            }
            TiledRaster::from_slice(cols, rows, &out)
        }
        let or = self.spec.rows as i64;
        let f = |r: &TiledRaster<f32>| place(&r.to_vec(), oc, or, cols, rows, dx, dy, 0.0);
        let u = |r: &TiledRaster<u8>| place(&r.to_vec(), oc, or, cols, rows, dx, dy, 0u8);
        let mut d = self.clone();
        d.spec = ns;
        d.base = f(&self.base);
        for (n, o) in d.layers.iter_mut().zip(&self.layers) {
            n.delta = f(&o.delta);
            n.mask = o.mask.as_ref().map(f);
        }
        d.protect = f(&self.protect);
        d.selection = f(&self.selection);
        d.material_paint = place(&self.material_paint.to_vec(), oc, or, cols, rows, dx, dy, NO_OVERRIDE);
        d.veg_masks = self.veg_masks.iter().map(|(k, m)| (k.clone(), u(m))).collect();
        for (n, o) in d.named_masks.iter_mut().zip(&self.named_masks) {
            n.values = f(&o.values);
        }
        d.lakes.retain_mut(|l| match l.limit {
            None => true,
            Some([a, b, c, e]) => {
                let m = |v: u32, o: i64, n: u32| (v as i64 + o).clamp(0, n as i64 - 1) as u32;
                l.limit = Some([m(a, dx, cols), m(b, dy, rows), m(c, dx, cols), m(e, dy, rows)]);
                true
            }
        });
        Ok(d)
    }

    /// Crop (F122): keeps only the samples in `rect`.
    pub fn cropped(&self, rect: Rect) -> Result<Document, String> {
        let full = self.spec.full_rect();
        let r = rect.intersect(full);
        if r.is_empty() {
            return Err("the crop rectangle is outside the terrain".into());
        }
        self.regrid(r.width(), r.height(), -(r.x0 as i64), -(r.y0 as i64))
    }

    /// Stitch (F122): appends another terrain's heights (`heights`, relative to its own origin.y, re-based to this
    /// one's) and resolved materials (`materials`, one per sample, become painted materials) on `side`. The edge it
    /// joins must have the same number of samples and the spacing must match.
    pub fn stitched(&self, heights: &Heightfield, materials: &[u8], side: Side) -> Result<Document, String> {
        let (s, o) = (self.spec, *heights.spec());
        if (s.spacing - o.spacing).abs() > 1e-4 {
            return Err(format!("the other terrain has {} studs per sample, this one {}", o.spacing, s.spacing));
        }
        let along = matches!(side, Side::East | Side::West);
        if (along && o.rows != s.rows) || (!along && o.columns != s.columns) {
            return Err(format!("edges do not match: {} × {} next to {} × {}", o.columns, o.rows, s.columns, s.rows));
        }
        let (cols, rows) = if along { (s.columns + o.columns, s.rows) } else { (s.columns, s.rows + o.rows) };
        let (dx, dy, ox, oy) = match side {
            Side::East => (0, 0, s.columns, 0),
            Side::West => (o.columns as i64, 0, 0, 0),
            Side::South => (0, 0, 0, s.rows),
            Side::North => (0, o.rows as i64, 0, 0),
        };
        let mut d = self.regrid(cols, rows, dx, dy)?;
        let shift = o.origin[1] - s.origin[1];
        let rect = Rect { x0: ox, y0: oy, x1: ox + o.columns, y1: oy + o.rows };
        let rw = o.columns;
        let h = heights.heights();
        d.base.update_rect(rect, |i, j, v| *v = h[((j - oy) * rw + (i - ox)) as usize] + shift);
        d.material_paint.update_rect(rect, |i, j, v| *v = materials[((j - oy) * rw + (i - ox)) as usize]);
        Ok(d)
    }

    /// Resample (F121): the same footprint and origin at a new sample `spacing`. Every per-sample raster follows:
    /// heights, layer deltas and masks, protection, selection and saved masks bilinearly (edges clamped); painted
    /// materials and plant masks by nearest sample; lake limit rectangles are scaled. World-placed data (splines,
    /// objects, markers, water levels) is unchanged. Downsampling loses detail finer than the new spacing.
    pub fn resampled(&self, spacing: f32) -> Result<Document, String> {
        let (w, l) = self.spec.footprint();
        let mut ns = TerrainSpec::from_footprint(w, l, spacing).map_err(|e| e.to_string())?;
        ns.origin = self.spec.origin;
        let os = self.spec;
        // Axis-aligned grids: old fractional grid coordinate of each new column and row.
        let gx: Vec<f32> = (0..ns.columns).map(|i| os.world_to_grid(ns.sample_xz(i, 0).0, 0.0).0.clamp(0.0, (os.columns - 1) as f32)).collect();
        let gz: Vec<f32> = (0..ns.rows).map(|j| os.world_to_grid(0.0, ns.sample_xz(0, j).1).1.clamp(0.0, (os.rows - 1) as f32)).collect();
        let oc = os.columns as usize;
        let lin = |r: &TiledRaster<f32>| {
            let v = r.to_vec();
            let mut out = Vec::with_capacity(ns.sample_count());
            for &z in &gz {
                let (j0, fz) = (z.floor() as usize, z.fract());
                let j1 = (j0 + 1).min(os.rows as usize - 1);
                for &x in &gx {
                    let (i0, fx) = (x.floor() as usize, x.fract());
                    let i1 = (i0 + 1).min(oc - 1);
                    let top = v[j0 * oc + i0] * (1.0 - fx) + v[j0 * oc + i1] * fx;
                    let bottom = v[j1 * oc + i0] * (1.0 - fx) + v[j1 * oc + i1] * fx;
                    out.push(top * (1.0 - fz) + bottom * fz);
                }
            }
            TiledRaster::from_slice(ns.columns, ns.rows, &out)
        };
        let near = |r: &TiledRaster<u8>| {
            let v = r.to_vec();
            let out: Vec<u8> = gz.iter().flat_map(|&z| gx.iter().map(move |&x| (z.round() as usize, x.round() as usize))).map(|(j, i)| v[j * oc + i]).collect();
            TiledRaster::from_slice(ns.columns, ns.rows, &out)
        };
        let mut d = self.clone();
        d.spec = ns;
        d.base = lin(&self.base);
        for (n, o) in d.layers.iter_mut().zip(&self.layers) {
            n.delta = lin(&o.delta);
            n.mask = o.mask.as_ref().map(lin);
        }
        d.protect = lin(&self.protect);
        d.selection = lin(&self.selection);
        d.material_paint = near(&self.material_paint);
        d.veg_masks = self.veg_masks.iter().map(|(k, m)| (k.clone(), near(m))).collect();
        for (n, o) in d.named_masks.iter_mut().zip(&self.named_masks) {
            n.values = lin(&o.values);
        }
        let (sx, sz) = (ns.columns as f32 / os.columns as f32, ns.rows as f32 / os.rows as f32);
        for lake in &mut d.lakes {
            lake.limit = lake.limit.map(|[a, b, c, e]| {
                let f = |v: u32, s: f32, n: u32| ((v as f32 * s).round() as u32).min(n - 1);
                [f(a, sx, ns.columns), f(b, sz, ns.rows), f(c, sx, ns.columns), f(e, sz, ns.rows)]
            });
        }
        Ok(d)
    }

    /// Marks a clearing (F101): `mask.clearing` (a plant mask) becomes 255 where `weights` (row-major over `rect`)
    /// is above one half. Inert until a plant layer excludes the mask ([`Document::auto_clearings`]).
    pub fn mark_clearing(&mut self, rect: Rect, weights: &[f32]) {
        let (c, r) = (self.spec.columns, self.spec.rows);
        let rw = rect.width();
        let m = self.veg_masks.entry(CLEARING_MASK.to_string()).or_insert_with(|| crate::tiles::TiledRaster::new(c, r, 0u8));
        m.update_rect(rect, |i, j, v| {
            if weights[((j - rect.y0) * rw + (i - rect.x0)) as usize] > 0.5 {
                *v = 255;
            }
        });
    }

    /// Automatic clearings (F101): every plant layer keeps `margin` studs from the edges of roads and paths (with a
    /// `margin`/2 fade) and excludes `mask.clearing` (building pads and painted paths). Existing road/path distance
    /// rules are replaced; layers already at the rule or mask-reference limits are skipped. Returns the layers changed.
    pub fn auto_clearings(&mut self, margin: f64) -> usize {
        use crate::vegetation::{DistanceRule, MaskRef, Measure};
        let mut n = 0;
        for l in &mut self.vegetation {
            let mut t = l.clone();
            t.rules.distance.retain(|d| d.target != "road" && d.target != "path");
            for target in ["road", "path"] {
                t.rules.distance.push(DistanceRule { target: target.into(), splines: None, measure: Measure::Edge, min: Some(margin), max: None, fade: margin * 0.5 });
            }
            if !t.rules.masks.exclude.iter().any(|m| m.payload == CLEARING_MASK) {
                t.rules.masks.exclude.push(MaskRef { payload: CLEARING_MASK.into(), threshold: 0.5 });
            }
            if t != *l && t.validate().is_ok() {
                *l = t;
                n += 1;
            }
        }
        if n > 0 {
            let (c, r) = (self.spec.columns, self.spec.rows);
            self.veg_masks.entry(CLEARING_MASK.to_string()).or_insert_with(|| crate::tiles::TiledRaster::new(c, r, 0u8));
        }
        n
    }

    /// Path painter (F81): flattens a strip along a freehand `stroke` (world x/z) into layer `id` and paints
    /// `material` on it. A temporary path spline does the work: elevations follow `composite` under the stroke,
    /// averaged over 3 points each side (no grade limit); full strength over `width`, then `softness` studs of
    /// falloff. Selection and protection limit both parts. Returns whether anything changed.
    pub fn paint_path(&mut self, id: u64, composite: &Heightfield, stroke: &[[f32; 2]], width: f32, softness: f32, material: Option<Material>) -> Result<bool, EditError> {
        self.editable_layer(id)?;
        let pts = simplify_lasso(stroke, (width * 0.5).max(self.spec.spacing), 1024);
        if pts.len() < 2 {
            return Ok(false);
        }
        let mut sp = Spline::new(0, crate::spline::SplineKind::Path, "Path painter", crate::ControlPoint::new(pts[0][0], pts[0][1], 0.0));
        sp.points = pts.iter().map(|p| crate::ControlPoint::new(p[0], p[1], 0.0)).collect();
        (sp.width, sp.falloff, sp.material) = (width.max(1.0), softness.max(0.0), material);
        sp.settings.max_grade_pct = 1.0e6; // shortcut: smoothing only, no grade limit; use a Path spline for graded paths
        let ys = sp.fit_profile(|p| composite.surface_height(p.x, p.z).unwrap_or(p.y), 3);
        for (p, y) in sp.points.iter_mut().zip(ys) {
            p.y = y;
        }
        let pl = sp.polyline();
        let Some(rect) = sp.bounds_of(&self.spec, &pl) else { return Ok(false) };
        let old = composite.read_rect(rect);
        let mut new = old.clone();
        sp.apply(&self.spec, rect, &mut new, &vec![0.0; old.len()], &pl);
        let change: Vec<f32> = new.iter().zip(&old).map(|(a, b)| a - b).collect();
        let mut any = self.apply_height_change(id, rect, &change)?;
        // F101: the strip is a clearing for plant layers that exclude it.
        let mut strip = vec![crate::spline::NO_MATERIAL; old.len()];
        Spline { material: Some(Material::Grass), ..sp.clone() }.paint_material(&self.spec, rect, &mut strip, &pl);
        let w: Vec<f32> = strip.iter().map(|m| if *m == crate::spline::NO_MATERIAL { 0.0 } else { 1.0 }).collect();
        self.mark_clearing(rect, &w);
        if material.is_some() {
            let mut out = vec![crate::spline::NO_MATERIAL; old.len()];
            sp.paint_material(&self.spec, rect, &mut out, &pl);
            let ew = self.edit_weights(rect);
            let rw = rect.width();
            self.material_paint.update_rect(rect, |i, j, v| {
                let k = ((j - rect.y0) * rw + (i - rect.x0)) as usize;
                if out[k] != crate::spline::NO_MATERIAL && ew[k] >= 0.5 && *v != out[k] {
                    *v = out[k];
                    any = true;
                }
            });
        }
        Ok(any)
    }

    /// Bounding rectangle of the active selection.
    pub fn bounding_rect_of_selection(&self) -> Option<Rect> {
        if !self.selection_active {
            return None;
        }
        let (c, r) = self.selection.dims();
        let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
        for j in 0..r {
            for i in 0..c {
                if self.selection.get(i, j) > 0.0 {
                    x0 = x0.min(i);
                    y0 = y0.min(j);
                    x1 = x1.max(i + 1);
                    y1 = y1.max(j + 1);
                }
            }
        }
        (x0 < x1).then_some(Rect { x0, y0, x1, y1 })
    }

    /// Applies a material preset (F69): remaps painted overrides, rule materials and the default material, and
    /// merges its colours into the Roblox material colours. Splines, lakes and plants keep their own materials.
    pub fn apply_material_preset(&mut self, p: &crate::material::MaterialPreset) {
        if self.material_paint.constant_value() != Some(crate::material::NO_OVERRIDE) {
            let full = self.spec.full_rect();
            self.material_paint.update_rect(full, |_, _, v| {
                if let Some(m) = Material::from_index(*v) {
                    *v = p.map(m).index();
                }
            });
        }
        for r in &mut self.material_rules {
            r.material = p.map(r.material);
            if let Some(x) = &mut r.mix {
                x.material = p.map(x.material);
            }
        }
        self.default_material = p.map(self.default_material);
        for g in &mut self.material_gradient {
            g.material = p.map(g.material);
        }
        if !p.colors.is_empty() {
            let rs = self.roblox_settings.get_or_insert_with(Default::default);
            rs.material_colors.extend(p.colors.iter().map(|(k, c)| (k.clone(), *c)));
        }
    }

    /// Whether plant layer `l` stops at the tree line (F72): its maximum elevation is the line.
    pub fn stops_at_tree_line(&self, l: &crate::vegetation::VegetationLayer) -> bool {
        self.tree_line.is_some_and(|t| l.rules.elevation[1] == Some(t as f64))
    }

    /// Moves the tree line (F72). Layers at the old line follow it (None removes their maximum elevation). Turning
    /// it on puts the large-plant (Hero) layers without a maximum elevation at the line; the panel lists them.
    pub fn set_tree_line(&mut self, line: Option<f32>) {
        let old = self.tree_line.map(f64::from);
        let new = line.map(f64::from);
        for l in &mut self.vegetation {
            let follow = match old {
                Some(_) => l.rules.elevation[1] == old,
                None => l.category == crate::vegetation::Category::Hero && l.rules.elevation[1].is_none(),
            };
            if follow {
                l.rules.elevation[1] = new;
            }
        }
        self.tree_line = line;
    }

    /// Makes plant layer `index` stop at the tree line, or removes its maximum elevation.
    pub fn set_stops_at_tree_line(&mut self, index: usize, on: bool) {
        if let (Some(t), Some(l)) = (self.tree_line, self.vegetation.get_mut(index)) {
            l.rules.elevation[1] = on.then_some(f64::from(t));
        }
    }

    /// Resolved material indices for `rect` (row-major), using `composite` for elevation and slope.
    pub fn resolve_materials(&self, composite: &Heightfield, rect: Rect, out: &mut Vec<u8>) {
        out.clear();
        let water = self.water_distance(composite);
        for (_, v) in par_bands(rect, |b| self.resolve_band(composite, b, water.as_deref())) {
            out.extend_from_slice(&v);
        }
    }

    /// Distance to water (studs, full raster) when a rule needs it (F60): ocean, lakes and filling rivers, from the
    /// same water grid as the preview and the export.
    /// shortcut: recomputed on every resolve (full-raster flood + chamfer); cache per composite revision if painting
    /// with water rules becomes slow on large terrains.
    fn water_distance(&self, composite: &Heightfield) -> Option<Vec<f32>> {
        if !self.material_rules.iter().any(|r| r.uses_water()) {
            return None;
        }
        let s = self.spec;
        let h = composite.heights();
        let ocean = self.water_level.map(|w| crate::water::Ocean { surface: w, coverage: self.ocean_coverage });
        let mut lakes = self.lakes.clone();
        let (bodies, _) = crate::water::bodies_raster(&s, h, ocean, &mut lakes);
        let rivers: Vec<Vec<crate::spline::SampleF32>> = self.splines.iter().filter(|sp| crate::water::fills_water(sp)).map(|sp| sp.polyline_f32()).collect();
        let refs: Vec<&[crate::spline::SampleF32]> = rivers.iter().map(|v| v.as_slice()).collect();
        let grid = crate::water::surface_grid(&s, Some(&bodies), ocean.map(|o| (o.surface, o.coverage == OceanCoverage::Mask)), &lakes, &refs);
        let wet: Vec<bool> = grid.iter().zip(h).map(|(w, h)| !w.is_nan() && *w > *h).collect();
        Some(crate::analysis::distance_to(s.columns, s.rows, s.spacing, &wet))
    }

    fn resolve_band(&self, composite: &Heightfield, rect: Rect, water: Option<&[f32]>) -> Vec<u8> {
        let mut out = Vec::with_capacity(rect.width() as usize * rect.height() as usize);
        let s = self.spec;
        let paint = self.material_paint.read_rect(rect);
        let need_masks = self.material_rules.iter().any(|r| r.enabled && r.mask != material::RuleMask::Any);
        let (sel, prot) = if need_masks {
            (self.selection.read_rect(rect), self.protect.read_rect(rect))
        } else {
            (vec![], vec![])
        };
        let w = rect.width() as usize;
        // Biome regions (F61): per rule, the band of its region mask (missing mask = region nowhere).
        let regions: Vec<Option<Vec<u8>>> = self
            .material_rules
            .iter()
            .map(|r| r.region.as_ref().map(|p| self.veg_masks.get(p).map_or_else(|| vec![0; w * rect.height() as usize], |m| m.read_rect(rect))))
            .collect();
        // Spline materials (later splines win) sit between painted overrides and rules.
        let mut spl: Option<Vec<u8>> = None;
        for sp in self.splines.iter().filter(|s| s.enabled && s.paints()) {
            if sp.bounds(&s).is_none_or(|b| b.intersect(rect).is_empty()) {
                continue;
            }
            sp.paint_material(&s, rect, spl.get_or_insert_with(|| vec![NO_OVERRIDE; w * rect.height() as usize]), &sp.polyline());
        }
        for j in rect.y0..rect.y1 {
            for i in rect.x0..rect.x1 {
                let k = (j - rect.y0) as usize * w + (i - rect.x0) as usize;
                if paint[k] != NO_OVERRIDE {
                    out.push(paint[k]);
                    continue;
                }
                if let Some(m) = spl.as_ref().map(|m| m[k]).filter(|m| *m != NO_OVERRIDE) {
                    out.push(m);
                    continue;
                }
                let h = composite.get(i, j);
                let slope = slope_deg(composite, i, j, s.spacing);
                let (x, z) = s.sample_xz(i, j);
                if self.snow_line.is_some_and(|sl| sl.covers(x, z, h, slope)) {
                    out.push(Material::Snow.index());
                    continue;
                }
                let (sv, pv) = if need_masks { (if self.selection_active { sel[k] } else { 0.0 }, prot[k]) } else { (0.0, 0.0) };
                let wd = water.map_or(f32::MAX, |w| w[(j * s.columns + i) as usize]);
                let m = self
                    .material_rules
                    .iter()
                    .zip(&regions)
                    .find(|(r, reg)| reg.as_ref().is_none_or(|reg| reg[k] >= 128) && r.matches(h, slope, sv, pv, wd))
                    .map_or_else(
                        || material::gradient_at(&self.material_gradient, h).unwrap_or(self.default_material),
                        |(r, _)| r.material_at(x, z),
                    );
                out.push(m.index());
            }
        }
        out
    }

    /// Estimated bytes not shared with `prev` (for the undo budget).
    pub fn unshared_bytes(&self, prev: Option<&Document>) -> usize {
        let f = TiledRaster::<f32>::tile_bytes();
        let u = TiledRaster::<u8>::tile_bytes();
        let mut bytes = self.base.unshared_tiles(prev.map(|p| &p.base)) * f
            + self.protect.unshared_tiles(prev.map(|p| &p.protect)) * f
            + self.selection.unshared_tiles(prev.map(|p| &p.selection)) * f
            + self.material_paint.unshared_tiles(prev.map(|p| &p.material_paint)) * u;
        for l in &self.layers {
            let pl = prev.and_then(|p| p.layer(l.id));
            bytes += l.delta.unshared_tiles(pl.map(|p| &p.delta)) * f;
            if let Some(m) = &l.mask {
                bytes += m.unshared_tiles(pl.and_then(|p| p.mask.as_ref())) * f;
            }
        }
        // [wave2:B] begin
        for (id, m) in &self.veg_masks {
            bytes += m.unshared_tiles(prev.and_then(|p| p.veg_masks.get(id))) * u;
        }
        // [wave2:B] end
        for m in &self.named_masks {
            bytes += m.values.unshared_tiles(prev.and_then(|p| p.named_masks.iter().find(|q| q.id == m.id)).map(|q| &q.values)) * f;
        }
        bytes + 4096
    }

    /// Composite region that may differ from `other` (None = identical inputs).
    pub fn changed_region(&self, other: &Document) -> Option<Rect> {
        let full = self.spec.full_rect();
        if self.spec != other.spec || self.layers.len() != other.layers.len() {
            return Some(full);
        }
        let mut r: Option<Rect> = None;
        let mut add = |x: Option<Rect>| {
            if let Some(x) = x {
                r = Some(r.map_or(x, |o| o.union(x)));
            }
        };
        add(self.base.changed_rect(&other.base));
        add(self.protect.changed_rect(&other.protect));
        add(self.selection.changed_rect(&other.selection));
        add(self.material_paint.changed_rect(&other.material_paint));
        if self.selection_active != other.selection_active
            || self.material_rules != other.material_rules
            || self.default_material != other.default_material
        {
            add(Some(full));
        }
        for (a, b) in self.layers.iter().zip(&other.layers) {
            if a.id != b.id || a.visible != b.visible || a.opacity != b.opacity || a.mode != b.mode || a.mask.is_some() != b.mask.is_some() {
                add(Some(full));
            }
            add(a.delta.changed_rect(&b.delta));
            if let (Some(x), Some(y)) = (&a.mask, &b.mask) {
                add(x.changed_rect(y));
            }
        }
        // Splines: old and new bounds of anything that differs.
        let ids: Vec<u64> = self.splines.iter().chain(&other.splines).map(|s| s.id).collect();
        for id in ids {
            let a = self.splines.iter().find(|s| s.id == id);
            let b = other.splines.iter().find(|s| s.id == id);
            if a != b {
                for s in [a, b].into_iter().flatten() {
                    add(s.bounds(&self.spec));
                }
            }
        }
        if self.splines.iter().map(|s| s.id).ne(other.splines.iter().map(|s| s.id)) {
            add(Some(full));
        }
        r
    }
}

/// Splits `rect` into full-width row bands and maps them in parallel when large.
/// Results are returned in row order.
pub fn par_bands<T: Send>(rect: Rect, f: impl Fn(Rect) -> T + Sync) -> Vec<(Rect, T)> {
    let area = rect.width() as usize * rect.height() as usize;
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(16) as u32;
    if area < 131_072 || threads <= 1 || rect.height() < threads * 4 {
        return vec![(rect, f(rect))];
    }
    let band = rect.height().div_ceil(threads);
    let bands: Vec<Rect> = (0..threads)
        .map(|k| Rect { y0: rect.y0 + k * band, y1: (rect.y0 + (k + 1) * band).min(rect.y1), ..rect })
        .filter(|b| !b.is_empty())
        .collect();
    std::thread::scope(|sc| {
        let f = &f;
        let hs: Vec<_> = bands.iter().map(|b| sc.spawn(move || (*b, f(*b)))).collect();
        hs.into_iter().map(|h| h.join().expect("evaluation thread panicked")).collect()
    })
}

/// A random 128-bit identifier (hex), from the OS-seeded hasher and the clock.
pub fn new_project_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut a = std::collections::hash_map::RandomState::new().build_hasher();
    a.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
    a.write_u32(std::process::id());
    let mut b = std::collections::hash_map::RandomState::new().build_hasher();
    b.write_u64(a.finish());
    format!("{:016x}{:016x}", a.finish(), b.finish())
}

pub fn slope_deg(h: &Heightfield, i: u32, j: u32, spacing: f32) -> f32 {
    let s = h.spec();
    let (i0, i1) = (i.saturating_sub(1), (i + 1).min(s.columns - 1));
    let (j0, j1) = (j.saturating_sub(1), (j + 1).min(s.rows - 1));
    let dx = (h.get(i1, j) - h.get(i0, j)) / ((i1 - i0).max(1) as f32 * spacing);
    let dz = (h.get(i, j1) - h.get(i, j0)) / ((j1 - j0).max(1) as f32 * spacing);
    (dx * dx + dz * dz).sqrt().atan().to_degrees()
}

/// What a generated mask measures (F15).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaskMeasure {
    /// Studs above the datum.
    Height,
    /// Degrees.
    Slope,
    /// Studs: the mean of the 4 neighbours minus the sample. Positive in hollows and valleys, negative on ridges.
    Curvature,
}

impl MaskMeasure {
    pub const ALL: [MaskMeasure; 3] = [MaskMeasure::Height, MaskMeasure::Slope, MaskMeasure::Curvature];
    pub fn label(self) -> &'static str {
        match self {
            MaskMeasure::Height => "Height",
            MaskMeasure::Slope => "Slope",
            MaskMeasure::Curvature => "Curvature",
        }
    }
    pub fn unit(self) -> &'static str {
        if self == MaskMeasure::Slope { "°" } else { " studs" }
    }
    /// The measured value at sample (i, j) of `h`.
    pub fn value(self, h: &Heightfield, i: u32, j: u32) -> f32 {
        let s = h.spec();
        match self {
            MaskMeasure::Height => h.get(i, j),
            MaskMeasure::Slope => slope_deg(h, i, j, s.spacing),
            MaskMeasure::Curvature => {
                let (i0, i1) = (i.saturating_sub(1), (i + 1).min(s.columns - 1));
                let (j0, j1) = (j.saturating_sub(1), (j + 1).min(s.rows - 1));
                (h.get(i0, j) + h.get(i1, j) + h.get(i, j0) + h.get(i, j1)) * 0.25 - h.get(i, j)
            }
        }
    }
}

/// Combination rule for generated masks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MaskCombine {
    Replace,
    /// max(old, new)
    Union,
    /// min(old, 1 − new)
    Subtract,
    /// min(old, new)
    Intersect,
    /// old · new (F24)
    Multiply,
}

impl MaskCombine {
    pub const ALL: [MaskCombine; 5] = [MaskCombine::Replace, MaskCombine::Union, MaskCombine::Subtract, MaskCombine::Intersect, MaskCombine::Multiply];
    pub fn label(self) -> &'static str {
        match self {
            MaskCombine::Replace => "Replace",
            MaskCombine::Union => "Add (max)",
            MaskCombine::Subtract => "Subtract",
            MaskCombine::Intersect => "Intersect (min)",
            MaskCombine::Multiply => "Multiply",
        }
    }
    pub fn apply(self, old: f32, new: f32) -> f32 {
        match self {
            MaskCombine::Replace => new,
            MaskCombine::Union => old.max(new),
            MaskCombine::Subtract => old.min(1.0 - new),
            MaskCombine::Intersect => old.min(new),
            MaskCombine::Multiply => old * new,
        }
        .clamp(0.0, 1.0)
    }
    /// Whether samples where the new mask is 0 can change (they must all be visited).
    pub fn touches_outside(self) -> bool {
        matches!(self, MaskCombine::Intersect | MaskCombine::Multiply)
    }
}

/// A saved, named mask (F24; project format 6).
#[derive(Clone, Debug)]
pub struct NamedMask {
    pub id: u64,
    pub name: String,
    pub values: TiledRaster<f32>,
}

/// Named masks a project may hold.
pub const MAX_NAMED_MASKS: usize = 64;

/// Soft band membership: 1 inside [lo, hi], fading to 0 over `feather` outside.
pub fn band(v: f32, lo: f32, hi: f32, feather: f32) -> f32 {
    if v >= lo && v <= hi {
        return 1.0;
    }
    if feather <= 0.0 {
        return 0.0;
    }
    let d = if v < lo { lo - v } else { v - hi };
    (1.0 - d / feather).clamp(0.0, 1.0)
}

/// Mask value for an axis-aligned world rectangle with a soft edge of `feather` studs.
pub fn rect_mask_value(x: f32, z: f32, x0: f32, z0: f32, x1: f32, z1: f32, feather: f32) -> f32 {
    let dx = (x0 - x).max(x - x1).max(0.0);
    let dz = (z0 - z).max(z - z1).max(0.0);
    let d = (dx * dx + dz * dz).sqrt();
    if d == 0.0 {
        1.0
    } else if feather <= 0.0 {
        0.0
    } else {
        let t = (1.0 - d / feather).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }
}

/// Selection shapes (F20). Every shape is applied as a closed polygon in world x/z.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectShape {
    Rectangle,
    Ellipse,
    Lasso,
    Polygon,
    /// Click: area of similar height or slope (F21, [`magic_mask`]).
    Magic,
}

impl SelectShape {
    pub const ALL: [SelectShape; 5] = [SelectShape::Rectangle, SelectShape::Ellipse, SelectShape::Lasso, SelectShape::Polygon, SelectShape::Magic];
    pub fn label(self) -> &'static str {
        match self {
            SelectShape::Rectangle => "Rectangle",
            SelectShape::Ellipse => "Ellipse",
            SelectShape::Lasso => "Lasso",
            SelectShape::Polygon => "Polygon",
            SelectShape::Magic => "Magic",
        }
    }
}

/// Magic select settings (F21).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MagicSettings {
    pub by_slope: bool,
    /// ± studs (height) or degrees (slope) around the clicked sample.
    pub tolerance: f32,
    /// Soft edge beyond the tolerance, same unit.
    pub soft: f32,
    pub contiguous: bool,
}

impl Default for MagicSettings {
    fn default() -> Self {
        Self { by_slope: false, tolerance: 4.0, soft: 2.0, contiguous: true }
    }
}

/// Vertices of the ellipse inscribed in the box from `a` to `b` (64 segments).
pub fn ellipse_polygon(a: [f32; 2], b: [f32; 2]) -> Vec<[f32; 2]> {
    let (cx, cz) = ((a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5);
    let (rx, rz) = ((b[0] - a[0]).abs() * 0.5, (b[1] - a[1]).abs() * 0.5);
    (0..64).map(|k| {
        let t = k as f32 / 64.0 * std::f32::consts::TAU;
        [cx + rx * t.cos(), cz + rz * t.sin()]
    }).collect()
}

/// Mask value of a closed polygon (even-odd rule): 1 inside, a smoothstep fade over `feather` studs outside.
/// For an axis-aligned rectangle this equals [`rect_mask_value`].
pub fn polygon_mask_value(x: f32, z: f32, poly: &[[f32; 2]], feather: f32) -> f32 {
    let n = poly.len();
    if n < 3 {
        return 0.0;
    }
    let (mut inside, mut d2) = (false, f32::MAX);
    for k in 0..n {
        let (a, b) = (poly[k], poly[(k + 1) % n]);
        if (a[1] > z) != (b[1] > z) && x < a[0] + (z - a[1]) / (b[1] - a[1]) * (b[0] - a[0]) {
            inside = !inside;
        }
        let (ex, ez) = (b[0] - a[0], b[1] - a[1]);
        let len2 = ex * ex + ez * ez;
        let t = if len2 > 0.0 { (((x - a[0]) * ex + (z - a[1]) * ez) / len2).clamp(0.0, 1.0) } else { 0.0 };
        let (dx, dz) = (x - a[0] - t * ex, z - a[1] - t * ez);
        d2 = d2.min(dx * dx + dz * dz);
    }
    if inside {
        1.0
    } else if feather <= 0.0 {
        0.0
    } else {
        let t = (1.0 - d2.sqrt() / feather).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }
}

impl Document {
    /// Combines a polygon (world x/z) into the selection with a soft edge; Replace clears the old selection first.
    /// shortcut: cost is samples in the bounding box × vertices; callers keep polygons under ~256 vertices.
    pub fn select_polygon(&mut self, poly: &[[f32; 2]], feather: f32, combine: MaskCombine) {
        if poly.len() < 3 {
            return;
        }
        if !self.selection_active || combine == MaskCombine::Replace {
            self.selection.fill(0.0);
        }
        let spec = self.spec;
        // Outside the feathered shape the new value is 0: Replace, Add and Subtract leave samples as they are there.
        let area = if combine.touches_outside() {
            spec.full_rect()
        } else {
            let (mut x0, mut z0, mut x1, mut z1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
            for p in poly {
                (x0, z0, x1, z1) = (x0.min(p[0]), z0.min(p[1]), x1.max(p[0]), z1.max(p[1]));
            }
            let (gx0, gz0) = spec.world_to_grid(x0 - feather, z0 - feather);
            let (gx1, gz1) = spec.world_to_grid(x1 + feather, z1 + feather);
            let cl = |v: f32, n: u32| (v.max(0.0) as u32).min(n);
            Rect { x0: cl(gx0.floor(), spec.columns), y0: cl(gz0.floor(), spec.rows), x1: cl(gx1.ceil() + 1.0, spec.columns), y1: cl(gz1.ceil() + 1.0, spec.rows) }
        };
        let combine = if combine == MaskCombine::Replace { MaskCombine::Union } else { combine };
        self.selection.update_rect(area, |i, j, v| {
            let (x, z) = spec.sample_xz(i, j);
            *v = combine.apply(*v, polygon_mask_value(x, z, poly, feather));
        });
        self.selection_active = true;
    }
}

/// Magic select (F21): membership in `[ref − tolerance, ref + tolerance]` of the seed sample's height (studs) or slope
/// (degrees), fading to 0 over `soft` beyond it. `contiguous` keeps only the area connected (4-neighbour) to the seed
/// through samples with membership > 0. Returns one value per sample, row-major.
pub fn magic_mask(h: &Heightfield, seed: (u32, u32), by_slope: bool, tolerance: f32, soft: f32, contiguous: bool) -> Vec<f32> {
    let s = *h.spec();
    let (c, r) = (s.columns as usize, s.rows as usize);
    let value = |i: u32, j: u32| if by_slope { slope_deg(h, i, j, s.spacing) } else { h.get(i, j) };
    let reference = value(seed.0.min(s.columns - 1), seed.1.min(s.rows - 1));
    let (lo, hi) = (reference - tolerance.max(0.0), reference + tolerance.max(0.0));
    let mut out = vec![0.0f32; c * r];
    for j in 0..s.rows {
        for i in 0..s.columns {
            out[j as usize * c + i as usize] = band(value(i, j), lo, hi, soft);
        }
    }
    if contiguous {
        let mut keep = vec![false; c * r];
        let start = seed.1.min(s.rows - 1) as usize * c + seed.0.min(s.columns - 1) as usize;
        let mut stack = vec![start];
        keep[start] = true;
        while let Some(k) = stack.pop() {
            let (i, j) = (k % c, k / c);
            for (ni, nj) in [(i.wrapping_sub(1), j), (i + 1, j), (i, j.wrapping_sub(1)), (i, j + 1)] {
                if ni < c && nj < r {
                    let n = nj * c + ni;
                    if !keep[n] && out[n] > 0.0 {
                        keep[n] = true;
                        stack.push(n);
                    }
                }
            }
        }
        for (v, k) in out.iter_mut().zip(keep) {
            if !k {
                *v = 0.0;
            }
        }
    }
    out
}

impl Document {
    /// Combines a saved mask into the selection (F24).
    pub fn combine_named_into_selection(&mut self, id: u64, combine: MaskCombine) {
        if let Some(m) = self.named_masks.iter().find(|m| m.id == id) {
            let v = m.values.to_vec();
            self.combine_selection(&v, combine);
        }
    }

    /// Saves the current selection (all zeros when none is active) as a named mask; returns its id.
    pub fn save_selection_as(&mut self, name: &str) -> Option<u64> {
        if self.named_masks.len() >= MAX_NAMED_MASKS {
            return None;
        }
        let id = self.alloc_id();
        let values = if self.selection_active { self.selection.clone() } else { TiledRaster::new(self.spec.columns, self.spec.rows, 0.0) };
        self.named_masks.push(NamedMask { id, name: name.chars().take(80).collect(), values });
        Some(id)
    }

    /// Combines per-sample values (row-major, one per sample) into the selection; Replace clears it first.
    pub fn combine_selection(&mut self, values: &[f32], combine: MaskCombine) {
        if values.len() != self.spec.sample_count() {
            return;
        }
        if !self.selection_active || combine == MaskCombine::Replace {
            self.selection.fill(0.0);
        }
        let combine = if combine == MaskCombine::Replace { MaskCombine::Union } else { combine };
        let c = self.spec.columns as usize;
        self.selection.update_rect(self.spec.full_rect(), |i, j, v| *v = combine.apply(*v, values[j as usize * c + i as usize]));
        self.selection_active = true;
    }
}

/// Side of the terrain another map is stitched to (F122): East = +X, South = +Z.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    North,
    South,
    East,
    West,
}

impl Side {
    pub const ALL: [Side; 4] = [Side::North, Side::South, Side::East, Side::West];
    pub fn label(self) -> &'static str {
        match self {
            Side::North => "North (−Z)",
            Side::South => "South (+Z)",
            Side::East => "East (+X)",
            Side::West => "West (−X)",
        }
    }
}

/// Plant mask written by building pads and painted paths (F101).
pub const CLEARING_MASK: &str = "mask.clearing";

/// Thins a freehand lasso to at most `max` vertices, dropping points closer than `min_gap` studs to the last kept one.
pub fn simplify_lasso(points: &[[f32; 2]], min_gap: f32, max: usize) -> Vec<[f32; 2]> {
    let mut out: Vec<[f32; 2]> = Vec::new();
    for p in points {
        if out.last().is_none_or(|q| (p[0] - q[0]).hypot(p[1] - q[1]) >= min_gap) {
            out.push(*p);
        }
    }
    if out.len() > max {
        let step = out.len() as f32 / max as f32;
        out = (0..max).map(|k| out[(k as f32 * step) as usize]).collect();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heightfield::asymmetric_fixture;

    #[test]
    fn rules_can_use_the_distance_to_water() {
        // A ramp along +X from −20 to +20 studs; the sea at 0 covers the low half.
        let s = TerrainSpec::from_footprint(160.0, 16.0, 4.0).unwrap(); // 40 × 4
        let h = Heightfield::from_raw(s, (0..160).map(|k| (k % 40) as f32 - 20.0).collect()).unwrap();
        let mut d = Document::from_base(&h);
        d.water_level = Some(0.0);
        d.ocean_coverage = OceanCoverage::Footprint;
        // Sample 22 (h = 2) is 3 samples = 12 studs from the nearest wet sample (19, h = −1).
        d.material_rules = vec![MaterialRule { max_water_dist: 16.0, ..MaterialRule::new(Material::Mud) }];
        let mut m = Vec::new();
        d.resolve_materials(&h, s.full_rect(), &mut m);
        assert_eq!(m[2 * 40 + 22], Material::Mud.index(), "just above the waterline");
        assert_eq!(m[2 * 40 + 38], Material::Grass.index(), "far inland");
    }

    #[test]
    fn flythrough_passes_through_its_keys_and_turns_the_short_way() {
        let key = |x: f32, yaw: f32| CameraBookmark { name: String::new(), target: [x, 0.0, 0.0], yaw, pitch: 0.3, distance: 100.0, ortho: false };
        let keys = vec![key(0.0, 3.0), key(100.0, -3.0), key(200.0, -2.5)];
        let at = |t| flythrough_at(&keys, t).unwrap();
        assert_eq!((at(0.0).target, at(0.5).target, at(1.0).target), ([0.0; 3], [100.0, 0.0, 0.0], [200.0, 0.0, 0.0]));
        let mid = at(0.25).yaw; // 3.0 → −3.0 is 0.28 rad across ±π, not 6 rad back
        assert!((mid - (3.0 + 0.1416)).abs() < 0.01, "{mid}");
        assert!(flythrough_at(&[], 0.5).is_none() && flythrough_at(&keys[..1], 0.7).unwrap().target == [0.0; 3]);
    }

    #[test]
    fn tags_are_cleaned() {
        let t = clean_tags(["  island ".to_string(), "Island".into(), "".into(), "a\u{7}b".into(), "x".repeat(60)]);
        assert_eq!(t, vec!["island".to_string(), "ab".into(), "x".repeat(40)]);
    }

    #[test]
    fn crop_and_stitch_keep_world_positions() {
        let s = TerrainSpec::from_footprint(64.0, 32.0, 4.0).unwrap(); // 16 × 8
        let h = Heightfield::from_raw(s, (0..128u32).map(|k| (k % 16) as f32).collect()).unwrap();
        let mut d = Document::from_base(&h);
        d.material_paint.update_rect(Rect { x0: 4, y0: 2, x1: 5, y1: 3 }, |_, _, v| *v = Material::Rock.index());
        let c = d.cropped(Rect { x0: 4, y0: 2, x1: 12, y1: 6 }).unwrap();
        assert_eq!((c.spec.columns, c.spec.rows), (8, 4));
        assert_eq!(c.spec.sample_xz(0, 0), s.sample_xz(4, 2), "the kept samples stay where they were");
        assert_eq!((c.composite().get(0, 0), c.material_paint.get(0, 0)), (4.0, Material::Rock.index()));
        let other = Heightfield::from_raw(TerrainSpec { origin: [500.0, 3.0, 500.0], ..s }, vec![7.0; 128]).unwrap();
        let st = d.stitched(&other, &[Material::Sand.index(); 128], Side::West).unwrap();
        assert_eq!((st.spec.columns, st.spec.rows), (32, 8));
        assert_eq!(st.spec.sample_xz(16, 0), s.sample_xz(0, 0), "existing terrain keeps its world position");
        let comp = st.composite();
        assert_eq!((comp.get(0, 0), comp.get(16, 0), comp.get(31, 0)), (10.0, 0.0, 15.0), "other terrain re-based by origin.y + 3");
        assert_eq!(st.material_paint.get(3, 3), Material::Sand.index());
        assert!(d.stitched(&other, &[0; 128], Side::South).is_ok() && d.stitched(&Heightfield::flat(TerrainSpec::from_footprint(32.0, 16.0, 4.0).unwrap(), 0.0).unwrap(), &[0; 32], Side::East).is_err(), "4 rows next to 8");
    }

    #[test]
    fn resampling_keeps_the_footprint_and_the_shape() {
        let s = TerrainSpec::from_footprint(128.0, 64.0, 4.0).unwrap(); // 32 × 16, a ramp along x
        let h = Heightfield::from_raw(s, (0..512u32).map(|k| (k % 32) as f32).collect()).unwrap();
        let mut d = Document::from_base(&h);
        d.material_paint.update_rect(Rect { x0: 0, y0: 0, x1: 16, y1: 16 }, |_, _, v| *v = Material::Rock.index());
        let fine = d.resampled(2.0).unwrap();
        assert_eq!((fine.spec.columns, fine.spec.rows, fine.spec.footprint(), fine.spec.origin), (64, 32, s.footprint(), s.origin));
        let (c0, c1) = (d.composite(), fine.composite());
        for x in [-40.0f32, -2.0, 30.0] {
            let (a, b) = (c0.surface_height(x, 0.0).unwrap(), c1.surface_height(x, 0.0).unwrap());
            assert!((a - b).abs() < 0.6, "same surface at x = {x}: {a} vs {b}");
        }
        assert_eq!((fine.material_paint.get(10, 5), fine.material_paint.get(50, 5)), (Material::Rock.index(), NO_OVERRIDE));
        let coarse = d.resampled(8.0).unwrap();
        assert_eq!((coarse.spec.columns, coarse.spec.rows), (16, 8));
        assert!(d.resampled(3.0).is_err(), "128 studs is not a multiple of 3");
    }

    #[test]
    fn auto_clearings_add_road_path_rules_and_the_clearing_mask() {
        let s = TerrainSpec::from_footprint(64.0, 64.0, 4.0).unwrap();
        let mut d = Document::from_base(&Heightfield::flat(s, 0.0).unwrap());
        d.vegetation = crate::vegetation::presets::scene(crate::vegetation::presets::Scene::Meadow, 1).0;
        assert!(!d.vegetation.is_empty());
        let n = d.auto_clearings(6.0);
        assert_eq!(n, d.vegetation.len());
        for l in &d.vegetation {
            assert_eq!(l.rules.distance.iter().filter(|r| (r.target == "road" || r.target == "path") && r.min == Some(6.0)).count(), 2);
            assert!(l.rules.masks.exclude.iter().any(|m| m.payload == CLEARING_MASK));
        }
        assert_eq!(d.auto_clearings(6.0), 0, "idempotent");
        assert!(d.veg_masks.contains_key(CLEARING_MASK));
        d.mark_clearing(Rect { x0: 2, y0: 2, x1: 4, y1: 4 }, &[1.0, 0.2, 0.9, 0.0]);
        let m = &d.veg_masks[CLEARING_MASK];
        assert_eq!((m.get(2, 2), m.get(3, 2), m.get(2, 3), m.get(3, 3)), (255, 0, 255, 0));
    }

    #[test]
    fn path_painter_flattens_a_strip_and_paints_it() {
        let s = TerrainSpec::from_footprint(128.0, 128.0, 4.0).unwrap(); // 32 × 32
        let h = Heightfield::from_raw(s, (0..1024u32).map(|k| ((k % 32 * 7 + k / 32 * 13) % 5) as f32).collect()).unwrap();
        let mut d = Document::from_base(&h);
        let layer = d.active_layer;
        d.protect.update_rect(Rect { x0: 20, y0: 0, x1: 22, y1: 32 }, |_, _, v| *v = 1.0);
        // A freehand stroke along row 16, one point per stud.
        let (a, b) = (s.sample_xz(2, 16), s.sample_xz(29, 16));
        let stroke: Vec<[f32; 2]> = (0..=(b.0 - a.0) as i32).map(|k| [a.0 + k as f32, a.1]).collect();
        assert!(d.paint_path(layer, &h, &stroke, 12.0, 4.0, Some(Material::Cobblestone)).unwrap());
        let c = d.composite();
        for i in 6..26 {
            if (20..22).contains(&i) {
                assert_eq!((c.get(i, 16), d.material_paint.get(i, 16)), (h.get(i, 16), NO_OVERRIDE), "protected column {i} unchanged");
                continue;
            }
            let row = [c.get(i, 15), c.get(i, 16), c.get(i, 17)];
            assert!(row.iter().all(|v| (v - row[1]).abs() < 1e-3), "flat across the strip at column {i}: {row:?}");
            assert_eq!(d.material_paint.get(i, 16), Material::Cobblestone.index());
            assert_eq!(d.veg_masks[CLEARING_MASK].get(i, 16), 255, "the strip is marked as a clearing");
        }
        assert_eq!((c.get(10, 2), d.material_paint.get(10, 2)), (h.get(10, 2), NO_OVERRIDE), "beyond width + softness unchanged");
        // Along the strip the elevation follows the ground, smoothed: never outside the ground's range.
        assert!((6..20).all(|i| (0.0..=4.0).contains(&c.get(i, 16))));
        assert!(!d.paint_path(layer, &h, &stroke[..1], 12.0, 4.0, None).unwrap(), "a click is not a path");
    }

    #[test]
    fn curvature_is_positive_in_hollows_and_negative_on_ridges() {
        let s = TerrainSpec::from_footprint(20.0, 20.0, 4.0).unwrap(); // 5 × 5
        let mut hs = vec![10.0; 25];
        hs[2 * 5 + 1] = 6.0; // pit
        hs[2 * 5 + 3] = 18.0; // peak
        let h = Heightfield::from_raw(s, hs).unwrap();
        assert_eq!(MaskMeasure::Curvature.value(&h, 1, 2), 4.0);
        assert_eq!(MaskMeasure::Curvature.value(&h, 3, 2), -8.0);
        assert_eq!(MaskMeasure::Curvature.value(&h, 0, 0), 0.0, "flat (edge clamped)");
        assert_eq!(MaskMeasure::Height.value(&h, 3, 2), 18.0);
    }

    #[test]
    fn magic_select_takes_the_connected_similar_area() {
        let s = TerrainSpec::from_footprint(40.0, 40.0, 4.0).unwrap(); // 10 × 10
        // Two plateaus at 10 studs (columns 0-2 and 7-9) separated by a 30-stud wall.
        let hs: Vec<f32> = (0..100).map(|k| if (3..7).contains(&(k % 10)) { 40.0 } else { 10.0 }).collect();
        let h = Heightfield::from_raw(s, hs).unwrap();
        let near = magic_mask(&h, (1, 5), false, 2.0, 0.0, true);
        assert_eq!((near[5 * 10 + 1], near[5 * 10 + 8], near[5 * 10 + 4]), (1.0, 0.0, 0.0), "only the connected plateau");
        let all = magic_mask(&h, (1, 5), false, 2.0, 0.0, false);
        assert_eq!(all[5 * 10 + 8], 1.0, "non-contiguous takes both plateaus");
        let soft = magic_mask(&h, (1, 5), false, 2.0, 40.0, false);
        assert!(soft[5 * 10 + 4] > 0.0 && soft[5 * 10 + 4] < 1.0, "soft edge fades");
        let mut d = Document::from_base(&h);
        d.combine_selection(&near, MaskCombine::Replace);
        assert!(d.selection_active && d.selection.get(1, 5) == 1.0 && d.selection.get(8, 5) == 0.0);
        d.combine_selection(&all, MaskCombine::Subtract);
        assert_eq!(d.selection.get(1, 5), 0.0);
        // Named masks: save, then combine back.
        d.combine_selection(&near, MaskCombine::Replace);
        let a = d.save_selection_as("Left plateau").unwrap();
        d.combine_selection(&all, MaskCombine::Replace);
        let b = d.save_selection_as("Both plateaus").unwrap();
        d.combine_named_into_selection(a, MaskCombine::Replace);
        assert_eq!((d.selection.get(1, 5), d.selection.get(8, 5)), (1.0, 0.0));
        d.combine_named_into_selection(b, MaskCombine::Union);
        assert_eq!(d.selection.get(8, 5), 1.0);
        d.combine_named_into_selection(a, MaskCombine::Multiply);
        assert_eq!((d.selection.get(1, 5), d.selection.get(8, 5)), (1.0, 0.0), "multiply keeps the overlap");
        d.combine_named_into_selection(a, MaskCombine::Subtract);
        assert_eq!(d.selection.get(1, 5), 0.0);
    }

    #[test]
    fn polygon_selection_matches_the_rectangle_rule_and_combines() {
        let rect = [[-20.0, -10.0], [30.0, -10.0], [30.0, 25.0], [-20.0, 25.0]];
        for (x, z) in [(0.0, 0.0), (35.0, 0.0), (40.0, 30.0), (-26.0, -14.0), (100.0, 0.0)] {
            let a = polygon_mask_value(x, z, &rect, 8.0);
            let b = rect_mask_value(x, z, -20.0, -10.0, 30.0, 25.0, 8.0);
            assert!((a - b).abs() < 1e-5, "({x}, {z}): {a} vs {b}");
        }
        // A concave L: the notch is outside.
        let l = [[0.0, 0.0], [40.0, 0.0], [40.0, 10.0], [10.0, 10.0], [10.0, 40.0], [0.0, 40.0]];
        assert_eq!(polygon_mask_value(5.0, 30.0, &l, 0.0), 1.0);
        assert_eq!(polygon_mask_value(30.0, 30.0, &l, 0.0), 0.0);
        let e = ellipse_polygon([-10.0, -5.0], [10.0, 5.0]);
        assert_eq!(polygon_mask_value(0.0, 0.0, &e, 0.0), 1.0);
        assert_eq!(polygon_mask_value(9.0, 4.0, &e, 0.0), 0.0, "box corner is outside the ellipse");

        let mut d = doc();
        d.select_polygon(&rect, 0.0, MaskCombine::Replace);
        let inside = |d: &Document, x: f32, z: f32| {
            let (gx, gz) = d.spec.world_to_grid(x, z);
            d.selection.get(gx.round() as u32, gz.round() as u32)
        };
        assert!(d.selection_active && inside(&d, 0.0, 0.0) == 1.0 && inside(&d, 60.0, 0.0) == 0.0);
        d.select_polygon(&[[40.0, -10.0], [80.0, -10.0], [80.0, 10.0], [40.0, 10.0]], 0.0, MaskCombine::Union);
        assert!(inside(&d, 0.0, 0.0) == 1.0 && inside(&d, 60.0, 0.0) == 1.0, "add keeps the first shape");
        d.select_polygon(&[[-40.0, -40.0], [10.0, -40.0], [10.0, 40.0], [-40.0, 40.0]], 0.0, MaskCombine::Intersect);
        assert!(inside(&d, 0.0, 0.0) == 1.0 && inside(&d, 60.0, 0.0) == 0.0, "intersect keeps only the overlap");
        d.select_polygon(&[[-40.0, -40.0], [6.0, -40.0], [6.0, 40.0], [-40.0, 40.0]], 0.0, MaskCombine::Subtract);
        assert_eq!(inside(&d, 0.0, 0.0), 0.0, "subtract removes");
        assert_eq!(simplify_lasso(&[[0.0, 0.0], [0.5, 0.0], [4.0, 0.0], [8.0, 0.0]], 2.0, 10), vec![[0.0, 0.0], [4.0, 0.0], [8.0, 0.0]]);
        assert_eq!(simplify_lasso(&(0..1000).map(|k| [k as f32 * 4.0, 0.0]).collect::<Vec<_>>(), 1.0, 100).len(), 100);
    }

    fn doc() -> Document {
        Document::from_base(&asymmetric_fixture(TerrainSpec::from_footprint(256.0, 192.0, 4.0).unwrap()).unwrap())
    }

    #[test]
    fn snow_line_and_tree_line() {
        use crate::vegetation::Category;
        let h = Heightfield::flat(TerrainSpec::from_footprint(64.0, 64.0, 4.0).unwrap(), 10.0).unwrap();
        let mut d = Document::from_base(&h);
        d.material_paint.set(2, 2, Material::Sand.index());
        let mut m = Vec::new();
        d.snow_line = Some(crate::material::SnowLine { fuzz: 0.0, ..crate::material::SnowLine::new(5.0) });
        d.resolve_materials(&h, d.spec.full_rect(), &mut m);
        assert_eq!((m[0], m[2 * 16 + 2]), (Material::Snow.index(), Material::Sand.index()), "snow above the line; paint wins");
        d.snow_line = Some(crate::material::SnowLine { max_slope_deg: 40.0, ..crate::material::SnowLine::new(20.0) });
        d.resolve_materials(&h, d.spec.full_rect(), &mut m);
        assert_eq!(m[0], d.default_material.index(), "below the line");
        assert!(crate::material::SnowLine { height: f32::NAN, ..crate::material::SnowLine::new(0.0) }.sanitized().is_none());

        let (layers, _) = crate::vegetation::presets::scene(crate::vegetation::presets::Scene::Meadow, 1);
        d.vegetation = layers.into_iter().take(2).collect();
        d.vegetation[0].category = Category::Hero;
        d.vegetation[0].rules.elevation[1] = None;
        d.vegetation[1].category = Category::Clump;
        d.vegetation[1].rules.elevation[1] = Some(300.0);
        d.set_tree_line(Some(60.0));
        assert!(d.stops_at_tree_line(&d.vegetation[0]) && !d.stops_at_tree_line(&d.vegetation[1]), "turning it on takes the open Hero layers");
        d.set_tree_line(Some(80.0));
        assert_eq!((d.vegetation[0].rules.elevation[1], d.vegetation[1].rules.elevation[1]), (Some(80.0), Some(300.0)), "only layers at the line follow");
        d.set_stops_at_tree_line(1, true);
        d.set_tree_line(None);
        assert_eq!((d.vegetation[0].rules.elevation[1], d.vegetation[1].rules.elevation[1]), (None, None));
    }

    #[test]
    fn material_presets_remap_paint_rules_and_default() {
        let arctic = crate::material::builtin_material_presets().pop().unwrap();
        let mut d = doc();
        let untouched = d.material_paint.clone();
        d.apply_material_preset(&crate::material::MaterialPreset { colors: Default::default(), ..arctic.clone() });
        assert!(d.material_paint.same_storage(&untouched), "unpainted terrain is not copied");
        d.material_paint.set(3, 4, Material::Grass.index());
        d.material_paint.set(5, 4, Material::Water.index());
        d.material_rules = vec![MaterialRule::new(Material::Rock)];
        d.default_material = Material::Grass;
        d.apply_material_preset(&arctic);
        assert_eq!((d.material_paint.get(3, 4), d.material_paint.get(5, 4), d.material_paint.get(0, 0)), (Material::Snow.index(), Material::Water.index(), crate::material::NO_OVERRIDE));
        assert_eq!((d.material_rules[0].material, d.default_material), (Material::Slate, Material::Snow));
        assert!(d.roblox_settings.as_ref().unwrap().material_colors.contains_key("Snow"));
    }

    #[test]
    fn composition_rules() {
        let mut d = doc();
        let base = d.composite();
        let a = d.active_layer;
        let r = Rect { x0: 10, y0: 10, x1: 12, y1: 11 };
        d.apply_height_change(a, r, &[5.0, -3.0]).unwrap();
        let h = d.composite();
        assert_eq!(h.get(10, 10), base.get(10, 10) + 5.0);
        assert_eq!(h.get(11, 10), base.get(11, 10) - 3.0);
        d.layer_mut(a).unwrap().opacity = 0.5;
        assert_eq!(d.composite().get(10, 10), base.get(10, 10) + 2.5);
        d.layer_mut(a).unwrap().mode = BlendMode::RaiseOnly;
        assert_eq!(d.composite().get(11, 10), base.get(11, 10));
        d.layer_mut(a).unwrap().visible = false;
        assert_eq!(d.composite().heights(), base.heights());
    }

    #[test]
    fn protection_blocks_edits_exactly() {
        let mut d = doc();
        let a = d.active_layer;
        d.protect.set(5, 5, 1.0);
        d.protect.set(6, 5, 0.5);
        let r = Rect { x0: 5, y0: 5, x1: 8, y1: 6 };
        d.apply_height_change(a, r, &[4.0, 4.0, 4.0]).unwrap();
        let l = d.layer(a).unwrap();
        assert_eq!(l.delta.get(5, 5), 0.0);
        assert_eq!(l.delta.get(6, 5), 2.0);
        assert_eq!(l.delta.get(7, 5), 4.0);
        // Selection limits edits when active.
        d.selection_active = true;
        d.apply_height_change(a, r, &[1.0, 1.0, 1.0]).unwrap();
        assert_eq!(d.layer(a).unwrap().delta.get(7, 5), 4.0, "outside selection");
    }

    #[test]
    fn hidden_layer_refuses_edits() {
        let mut d = doc();
        let a = d.active_layer;
        d.layer_mut(a).unwrap().visible = false;
        assert_eq!(d.apply_height_change(a, Rect { x0: 0, y0: 0, x1: 1, y1: 1 }, &[1.0]), Err(EditError::LayerHidden));
    }

    #[test]
    fn merge_and_bake_preserve_composite() {
        let mut d = doc();
        let a = d.active_layer;
        d.apply_height_change(a, Rect { x0: 0, y0: 0, x1: 2, y1: 1 }, &[3.0, 1.0]).unwrap();
        let b = d.add_layer("Two", LayerSource::Sculpt, Some(a));
        d.active_layer = b;
        d.apply_height_change(b, Rect { x0: 1, y0: 0, x1: 3, y1: 1 }, &[2.0, 2.0]).unwrap();
        d.layer_mut(b).unwrap().opacity = 0.5;
        let before = d.composite();
        d.merge_down(b).unwrap();
        assert_eq!(d.layers.len(), 1);
        let after = d.composite();
        for (x, y) in before.heights().iter().zip(after.heights()) {
            assert!((x - y).abs() < 1e-5);
        }
        d.bake_layers_to_base();
        for (x, y) in before.heights().iter().zip(d.composite().heights()) {
            assert!((x - y).abs() < 1e-5);
        }
    }

    #[test]
    fn mask_combination() {
        assert_eq!(MaskCombine::Union.apply(0.3, 0.6), 0.6);
        assert!((MaskCombine::Subtract.apply(0.8, 0.6) - 0.4).abs() < 1e-6);
        assert_eq!(MaskCombine::Intersect.apply(0.3, 0.6), 0.3);
        assert!((MaskCombine::Multiply.apply(0.5, 0.6) - 0.3).abs() < 1e-6);
        assert_eq!(band(5.0, 0.0, 10.0, 2.0), 1.0);
        assert_eq!(band(11.0, 0.0, 10.0, 2.0), 0.5);
    }
}
