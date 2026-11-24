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

    /// Resolved material indices for `rect` (row-major), using `composite` for elevation and slope.
    pub fn resolve_materials(&self, composite: &Heightfield, rect: Rect, out: &mut Vec<u8>) {
        out.clear();
        for (_, v) in par_bands(rect, |b| self.resolve_band(composite, b)) {
            out.extend_from_slice(&v);
        }
    }

    fn resolve_band(&self, composite: &Heightfield, rect: Rect) -> Vec<u8> {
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
                let (sv, pv) = if need_masks { (if self.selection_active { sel[k] } else { 0.0 }, prot[k]) } else { (0.0, 0.0) };
                out.push(material::resolve(NO_OVERRIDE, &self.material_rules, self.default_material, h, slope, sv, pv).index());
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
}

impl MaskCombine {
    pub const ALL: [MaskCombine; 4] = [MaskCombine::Replace, MaskCombine::Union, MaskCombine::Subtract, MaskCombine::Intersect];
    pub fn label(self) -> &'static str {
        match self {
            MaskCombine::Replace => "Replace",
            MaskCombine::Union => "Add (max)",
            MaskCombine::Subtract => "Subtract",
            MaskCombine::Intersect => "Intersect (min)",
        }
    }
    pub fn apply(self, old: f32, new: f32) -> f32 {
        match self {
            MaskCombine::Replace => new,
            MaskCombine::Union => old.max(new),
            MaskCombine::Subtract => old.min(1.0 - new),
            MaskCombine::Intersect => old.min(new),
        }
        .clamp(0.0, 1.0)
    }
}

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heightfield::asymmetric_fixture;

    fn doc() -> Document {
        Document::from_base(&asymmetric_fixture(TerrainSpec::from_footprint(256.0, 192.0, 4.0).unwrap()).unwrap())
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
        assert_eq!(band(5.0, 0.0, 10.0, 2.0), 1.0);
        assert_eq!(band(11.0, 0.0, 10.0, 2.0), 0.5);
    }
}
