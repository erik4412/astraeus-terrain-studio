//! Heightmap import pipeline: source image → oriented, mapped, resampled float32 heights.
//!
//! Order of operations (identical for preview and commit):
//! 1. Select a channel. Luminance = 0.2126 R + 0.7152 G + 0.0722 B (Rec. 709
//!    coefficients) applied to the stored sample values; no gamma decoding.
//! 2. Mark invalid samples: non-finite values, the no-data value or range, and
//!    (if enabled) pixels whose alpha is 0. Transparent pixels are never read as 0.
//! 3. Orient: image row order → rotation (clockwise, viewed from above) → flip X → flip Z.
//!    After orientation, column index runs along +X and row index along +Z.
//! 4. Apply the no-data policy at source resolution (reject / fill / interpolate / clamp / mask).
//! 5. Map values to elevation over the whole image at once (never per tile):
//!    normalized `out_min + (v − src_min) / (src_max − src_min) · (out_max − out_min)`
//!    with values outside the source range clipped, or absolute `v · scale + offset`.
//!    A constant source maps to `out_min` without dividing by zero.
//! 6. Resample to the target grid with the chosen fit and filter. Invalid samples
//!    get zero weight; padding outside the source is reported.
//! 7. Clamp to ±1e6 studs; every output height is finite.

use std::collections::VecDeque;

use astraeus_core::heightfield::MAX_ABS_COORD;
use astraeus_core::{Heightfield, TerrainSpec};
use serde::{Deserialize, Serialize};

use crate::decode::{SampleType, SourceImage};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChannelSel {
    Gray,
    Red,
    Green,
    Blue,
    Alpha,
    Luminance,
    /// A named channel (EXR) by index into `SourceImage::channels`.
    Index(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RowOrder {
    /// Image row 0 is the min-Z (north) edge — the Astraeus and Roblox convention.
    TopIsMinZ,
    /// Image row 0 is the max-Z edge (bottom-up rasters).
    TopIsMaxZ,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Interpretation {
    Normalized,
    Absolute,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FitMode {
    /// Map the whole source onto the whole target (aspect may change).
    Stretch,
    /// Preserve aspect, cover the target, crop the overflow.
    Crop,
    /// Preserve aspect, fit inside the target, pad the rest.
    Pad,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Resample {
    /// Area when shrinking, bicubic when enlarging, nearest at 1:1.
    Auto,
    Nearest,
    Bilinear,
    Bicubic,
    Area,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoDataPolicy {
    /// Refuse to import when any sample is invalid.
    Reject,
    /// Replace invalid samples with `fill_value` (studs).
    Fill,
    /// Replace invalid samples from their nearest valid neighbours.
    Interpolate,
    /// Replace invalid samples with the lowest valid elevation.
    Clamp,
    /// Interpolate heights and keep a validity mask (layer import only).
    PreserveMask,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImportSettings {
    pub channel: ChannelSel,
    pub rotation: u16,
    pub flip_x: bool,
    pub flip_z: bool,
    pub row_order: RowOrder,
    pub interpretation: Interpretation,
    pub source_min: f64,
    pub source_max: f64,
    pub output_min: f32,
    pub output_max: f32,
    pub absolute_scale: f64,
    pub absolute_offset: f64,
    pub spacing: f32,
    pub columns: u32,
    pub rows: u32,
    pub fit: FitMode,
    pub resample: Resample,
    pub nodata_value: Option<f64>,
    pub nodata_range: Option<(f64, f64)>,
    pub transparent_is_nodata: bool,
    pub nodata_policy: NoDataPolicy,
    pub fill_value: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Stats {
    pub min: f64,
    pub max: f64,
    pub mean: f64,
    pub valid: u64,
    pub invalid: u64,
    pub nodata: u64,
}

impl ImportSettings {
    /// Sensible defaults for `src`: keep 1 source pixel per sample at 4 studs (larger
    /// spacing when the source exceeds the prototype's 2048-sample limit), map
    /// integers over their data range to 0–200 studs and keep floats absolute.
    pub fn suggest(src: &SourceImage) -> ImportSettings {
        let channel = if src.channels.len() == 1 {
            ChannelSel::Gray
        } else if src.channel("Y").is_some() {
            ChannelSel::Index(src.channels.iter().position(|c| c.name.eq_ignore_ascii_case("Y")).unwrap())
        } else if src.channels.len() >= 3 && rgb_equal(src) {
            ChannelSel::Red
        } else if src.channels.len() <= 2 {
            ChannelSel::Gray
        } else {
            ChannelSel::Luminance
        };
        let mut s = ImportSettings {
            channel,
            rotation: 0,
            flip_x: false,
            flip_z: false,
            row_order: RowOrder::TopIsMinZ,
            interpretation: if src.sample_type.is_float() { Interpretation::Absolute } else { Interpretation::Normalized },
            source_min: 0.0,
            source_max: 1.0,
            output_min: 0.0,
            output_max: 200.0,
            absolute_scale: 1.0,
            absolute_offset: 0.0,
            spacing: 4.0,
            columns: src.width,
            rows: src.height,
            fit: FitMode::Stretch,
            resample: Resample::Auto,
            nodata_value: src.nodata,
            nodata_range: None,
            transparent_is_nodata: true,
            nodata_policy: NoDataPolicy::Interpolate,
            fill_value: 0.0,
        };
        let st = stats(src, &s);
        if st.valid > 0 {
            s.source_min = st.min;
            s.source_max = st.max;
        }
        let max = astraeus_core::heightfield::MAX_SAMPLES_PER_AXIS;
        let k = (src.width.max(src.height) as f32 / max as f32).ceil().max(1.0);
        s.columns = ((src.width as f32 / k).round() as u32).max(2);
        s.rows = ((src.height as f32 / k).round() as u32).max(2);
        s.spacing = 4.0 * k;
        s
    }

    /// Oriented source size (after rotation).
    pub fn oriented_size(&self, src: &SourceImage) -> (u32, u32) {
        if self.rotation % 180 == 90 { (src.height, src.width) } else { (src.width, src.height) }
    }

    pub fn target_spec(&self) -> Result<TerrainSpec, String> {
        let spec = TerrainSpec::from_footprint(self.columns as f32 * self.spacing, self.rows as f32 * self.spacing, self.spacing).map_err(|e| e.to_string())?;
        Ok(spec)
    }

    pub fn validate(&self, src: &SourceImage) -> Result<(), String> {
        if !matches!(self.rotation, 0 | 90 | 180 | 270) {
            return Err("rotation must be 0, 90, 180 or 270 degrees".into());
        }
        channel_index(src, self.channel).ok_or("the selected channel does not exist in this file")?;
        let fin = |v: f64| v.is_finite();
        if !(fin(self.source_min) && fin(self.source_max) && fin(self.absolute_scale) && fin(self.absolute_offset)) {
            return Err("source range and scale must be finite".into());
        }
        if !(self.output_min.is_finite() && self.output_max.is_finite() && self.fill_value.is_finite()) {
            return Err("output elevations must be finite".into());
        }
        if self.interpretation == Interpretation::Normalized && self.source_max < self.source_min {
            return Err("source maximum is below source minimum".into());
        }
        if let Some((a, b)) = self.nodata_range {
            if !(a.is_finite() && b.is_finite() && a <= b) {
                return Err("no-data range must be finite with low ≤ high".into());
            }
        }
        self.target_spec().map(|_| ())
    }
}

fn rgb_equal(src: &SourceImage) -> bool {
    let (Some(r), Some(g), Some(b)) = (src.channel("R"), src.channel("G"), src.channel("B")) else { return false };
    let n = src.pixel_count();
    let step = (n / 4096).max(1);
    (0..n).step_by(step).all(|i| r.data.get(i) == g.data.get(i) && g.data.get(i) == b.data.get(i))
}

fn channel_index(src: &SourceImage, c: ChannelSel) -> Option<Vec<(usize, f64)>> {
    let find = |n: &str| src.channels.iter().position(|c| c.name.eq_ignore_ascii_case(n));
    let gray = find("Gray").or(find("Y")).or(find("R"));
    Some(match c {
        ChannelSel::Gray => vec![(gray?, 1.0)],
        ChannelSel::Red => vec![(find("R").or(find("Gray"))?, 1.0)],
        ChannelSel::Green => vec![(find("G")?, 1.0)],
        ChannelSel::Blue => vec![(find("B")?, 1.0)],
        ChannelSel::Alpha => vec![(find("A")?, 1.0)],
        ChannelSel::Luminance => match (find("R"), find("G"), find("B")) {
            (Some(r), Some(g), Some(b)) => vec![(r, 0.2126), (g, 0.7152), (b, 0.0722)],
            _ => vec![(gray?, 1.0)],
        },
        ChannelSel::Index(i) => (i < src.channels.len()).then(|| vec![(i, 1.0)])?,
    })
}

/// Selected channel values and validity, in source (file) order.
fn selected(src: &SourceImage, s: &ImportSettings) -> (Vec<f64>, Vec<bool>, u64) {
    let idx = channel_index(src, s.channel).unwrap_or_default();
    let alpha = if s.transparent_is_nodata && s.channel != ChannelSel::Alpha { src.channel("A") } else { None };
    let n = src.pixel_count();
    let mut vals = Vec::with_capacity(n);
    let mut ok = Vec::with_capacity(n);
    let mut nodata = 0u64;
    for k in 0..n {
        let v: f64 = idx.iter().map(|(c, w)| src.channels[*c].data.get(k) * w).sum();
        let mut good = v.is_finite();
        if good && (s.nodata_value == Some(v) || s.nodata_range.is_some_and(|(a, b)| v >= a && v <= b) || alpha.is_some_and(|a| a.data.get(k) == 0.0)) {
            good = false;
            nodata += 1;
        }
        vals.push(v);
        ok.push(good);
    }
    (vals, ok, nodata)
}

pub fn stats(src: &SourceImage, s: &ImportSettings) -> Stats {
    let (vals, ok, nodata) = selected(src, s);
    let (mut min, mut max, mut sum, mut valid) = (f64::INFINITY, f64::NEG_INFINITY, 0.0, 0u64);
    for (v, g) in vals.iter().zip(&ok) {
        if *g {
            min = min.min(*v);
            max = max.max(*v);
            sum += v;
            valid += 1;
        }
    }
    let invalid = vals.len() as u64 - valid - nodata;
    Stats { min, max, mean: if valid > 0 { sum / valid as f64 } else { f64::NAN }, valid, invalid, nodata }
}

#[derive(Clone, Debug, Default)]
pub struct ImportReport {
    pub source_width: u32,
    pub source_height: u32,
    pub oriented: (u32, u32),
    pub target: (u32, u32),
    pub invalid_source_samples: u64,
    pub clipped_low: u64,
    pub clipped_high: u64,
    pub padded_samples: u64,
    pub masked_samples: u64,
    pub resampled: bool,
    pub filter: Option<Resample>,
    /// Studs per source quantization step (integer sources).
    pub quantization_step: Option<f64>,
    pub constant_source: bool,
    pub warnings: Vec<String>,
}

#[derive(Debug)]
pub struct ImportResult {
    pub heights: Heightfield,
    /// 1 = valid, 0 = no-data (only with `PreserveMask`).
    pub mask: Option<Vec<f32>>,
    pub report: ImportReport,
}

/// Oriented grid: index (i along +X, j along +Z) → source pixel index.
struct Orient {
    w: usize,
    h: usize,
    sw: usize,
    sh: usize,
    rot: u16,
    flip_x: bool,
    flip_z: bool,
    bottom_up: bool,
}

impl Orient {
    fn new(src: &SourceImage, s: &ImportSettings) -> Self {
        let (sw, sh) = (src.width as usize, src.height as usize);
        let (w, h) = if s.rotation % 180 == 90 { (sh, sw) } else { (sw, sh) };
        Orient { w, h, sw, sh, rot: s.rotation, flip_x: s.flip_x, flip_z: s.flip_z, bottom_up: s.row_order == RowOrder::TopIsMaxZ }
    }
    #[inline]
    fn src_index(&self, i: usize, j: usize) -> usize {
        let i = if self.flip_x { self.w - 1 - i } else { i };
        let j = if self.flip_z { self.h - 1 - j } else { j };
        // Undo a clockwise rotation (viewed from above, +X right, +Z down).
        let (x, y) = match self.rot {
            90 => (j, self.sh - 1 - i),
            180 => (self.sw - 1 - i, self.sh - 1 - j),
            270 => (self.sw - 1 - j, i),
            _ => (i, j),
        };
        let y = if self.bottom_up { self.sh - 1 - y } else { y };
        y * self.sw + x
    }
}

/// Fills invalid cells from valid neighbours (breadth-first, averaging the already-known 4-neighbours).
fn interpolate(vals: &mut [f64], ok: &mut [bool], w: usize, h: usize) {
    let mut q = VecDeque::new();
    let mut seen = ok.to_vec();
    for j in 0..h {
        for i in 0..w {
            let k = j * w + i;
            if !ok[k] && neighbours(i, j, w, h).any(|n| ok[n]) {
                q.push_back(k);
                seen[k] = true;
            }
        }
    }
    while let Some(k) = q.pop_front() {
        let (i, j) = (k % w, k / w);
        let (mut sum, mut n) = (0.0, 0);
        for nb in neighbours(i, j, w, h) {
            if ok[nb] {
                sum += vals[nb];
                n += 1;
            }
        }
        vals[k] = if n > 0 { sum / n as f64 } else { 0.0 };
        ok[k] = true;
        for nb in neighbours(i, j, w, h) {
            if !seen[nb] {
                seen[nb] = true;
                q.push_back(nb);
            }
        }
    }
}

fn neighbours(i: usize, j: usize, w: usize, h: usize) -> impl Iterator<Item = usize> {
    let mut v = [usize::MAX; 4];
    if i > 0 {
        v[0] = j * w + i - 1;
    }
    if i + 1 < w {
        v[1] = j * w + i + 1;
    }
    if j > 0 {
        v[2] = (j - 1) * w + i;
    }
    if j + 1 < h {
        v[3] = (j + 1) * w + i;
    }
    v.into_iter().filter(|x| *x != usize::MAX)
}

fn cubic(t: f64) -> [f64; 4] {
    // Catmull-Rom weights for samples at -1, 0, 1, 2.
    let t2 = t * t;
    let t3 = t2 * t;
    [
        0.5 * (-t3 + 2.0 * t2 - t),
        0.5 * (3.0 * t3 - 5.0 * t2 + 2.0),
        0.5 * (-3.0 * t3 + 4.0 * t2 + t),
        0.5 * (t3 - t2),
    ]
}

/// How an imported heightmap becomes a layer's delta (F38: Max, Min and Average are Pro).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeightBlend {
    /// delta = imported (added on top of the terrain).
    Add,
    /// delta = imported − current: the result equals the import where the layer applies.
    SetTerrain,
    /// delta = max(0, imported − current): only raises toward the import.
    Max,
    /// delta = min(0, imported − current): only lowers toward the import.
    Min,
    /// delta = (imported − current) / 2: halfway between.
    Average,
}

impl HeightBlend {
    pub const ALL: [HeightBlend; 5] = [HeightBlend::Add, HeightBlend::SetTerrain, HeightBlend::Max, HeightBlend::Min, HeightBlend::Average];
    pub fn label(self) -> &'static str {
        match self {
            HeightBlend::Add => "Add imported heights",
            HeightBlend::SetTerrain => "Set terrain to imported heights",
            HeightBlend::Max => "Raise to imported heights (max)",
            HeightBlend::Min => "Lower to imported heights (min)",
            HeightBlend::Average => "Average with imported heights",
        }
    }
    /// Pro blend modes (F38).
    pub fn is_pro(self) -> bool {
        matches!(self, HeightBlend::Max | HeightBlend::Min | HeightBlend::Average)
    }
}

/// The layer delta for `imported` heights blended onto `current` (both on the project grid).
pub fn blend_delta(blend: HeightBlend, imported: &[f32], current: &[f32]) -> Vec<f32> {
    imported
        .iter()
        .zip(current)
        .map(|(&i, &c)| match blend {
            HeightBlend::Add => i,
            HeightBlend::SetTerrain => i - c,
            HeightBlend::Max => (i - c).max(0.0),
            HeightBlend::Min => (i - c).min(0.0),
            HeightBlend::Average => (i - c) * 0.5,
        })
        .collect()
}

/// A mask (F23) from a grayscale (or colour: luminance) image, resampled to `target` by the import pipeline.
/// Black = 0, white = 1 over the type's full range (floats: 0–1, clamped); no-data and transparent pixels become 0.
/// Row 0 of the image is min Z, as for heightmaps.
pub fn mask_from_image(src: &SourceImage, target: TerrainSpec) -> Result<Vec<f32>, String> {
    let mut s = ImportSettings::suggest(src);
    s.interpretation = Interpretation::Normalized;
    (s.source_min, s.source_max) = src.sample_type.integer_range().unwrap_or((0.0, 1.0));
    (s.output_min, s.output_max) = (0.0, 1.0);
    s.nodata_policy = NoDataPolicy::Fill;
    s.fill_value = 0.0;
    let r = run(src, &s, Some(target), false)?;
    Ok(r.heights.heights().iter().map(|v| v.clamp(0.0, 1.0)).collect())
}

/// Runs the pipeline. `target` overrides the settings' grid (used for layer import into an
/// existing project and for reduced-size previews); spacing then comes from `target`.
pub fn run(src: &SourceImage, s: &ImportSettings, target: Option<TerrainSpec>, mask_allowed: bool) -> Result<ImportResult, String> {
    s.validate(src)?;
    let spec = match target {
        Some(t) => t,
        None => s.target_spec()?,
    };
    let mut rep = ImportReport { source_width: src.width, source_height: src.height, ..Default::default() };
    // 1–2. Channel and validity.
    let (raw, raw_ok, _) = selected(src, s);
    // 3. Orientation.
    let o = Orient::new(src, s);
    let (w, h) = (o.w, o.h);
    rep.oriented = (w as u32, h as u32);
    let mut vals = vec![0.0f64; w * h];
    let mut ok = vec![false; w * h];
    for j in 0..h {
        for i in 0..w {
            let k = o.src_index(i, j);
            vals[j * w + i] = raw[k];
            ok[j * w + i] = raw_ok[k];
        }
    }
    drop(raw);
    let invalid = ok.iter().filter(|g| !**g).count() as u64;
    rep.invalid_source_samples = invalid;
    if invalid as usize == ok.len() {
        return Err("every sample is invalid or no-data".into());
    }
    // 4. No-data policy at source resolution.
    let valid_mask: Option<Vec<bool>> = (s.nodata_policy == NoDataPolicy::PreserveMask && invalid > 0).then(|| ok.clone());
    if invalid > 0 {
        match s.nodata_policy {
            NoDataPolicy::Reject => return Err(format!("{invalid} invalid or no-data samples; choose another no-data policy to import")),
            NoDataPolicy::PreserveMask if !mask_allowed => return Err("Preserve mask is only available when importing as a layer".into()),
            NoDataPolicy::Interpolate | NoDataPolicy::PreserveMask => interpolate(&mut vals, &mut ok, w, h),
            NoDataPolicy::Clamp => {
                let lo = vals.iter().zip(&ok).filter(|(_, g)| **g).map(|(v, _)| *v).fold(f64::INFINITY, f64::min);
                for (v, g) in vals.iter_mut().zip(ok.iter_mut()) {
                    if !*g {
                        *v = lo;
                        *g = true;
                    }
                }
            }
            NoDataPolicy::Fill => {}
        }
    }
    // 5. Global elevation mapping.
    let span = s.source_max - s.source_min;
    rep.constant_source = s.interpretation == Interpretation::Normalized && span <= 0.0;
    let out_span = (s.output_max - s.output_min) as f64;
    let map = |v: f64, rep: &mut ImportReport| -> f64 {
        match s.interpretation {
            Interpretation::Normalized => {
                if span <= 0.0 {
                    return s.output_min as f64;
                }
                let t = (v - s.source_min) / span;
                if t < 0.0 {
                    rep.clipped_low += 1;
                } else if t > 1.0 {
                    rep.clipped_high += 1;
                }
                s.output_min as f64 + t.clamp(0.0, 1.0) * out_span
            }
            Interpretation::Absolute => v * s.absolute_scale + s.absolute_offset,
        }
    };
    let elev: Vec<f64> = vals.iter().zip(&ok).map(|(v, g)| if *g { map(*v, &mut rep) } else { f64::NAN }).collect();
    // Quantization step in studs for integer sources.
    if !src.sample_type.is_float() {
        rep.quantization_step = Some(match s.interpretation {
            Interpretation::Normalized if span > 0.0 => out_span.abs() / span,
            Interpretation::Normalized => 0.0,
            Interpretation::Absolute => s.absolute_scale.abs(),
        });
    }
    // 6. Resample.
    let (tw, th) = (spec.columns as usize, spec.rows as usize);
    rep.target = (tw as u32, th as u32);
    let (sx_scale, sy_scale, ox, oy) = match s.fit {
        FitMode::Stretch => (w as f64 / tw as f64, h as f64 / th as f64, 0.0, 0.0),
        FitMode::Crop | FitMode::Pad => {
            let k = if s.fit == FitMode::Crop { (w as f64 / tw as f64).min(h as f64 / th as f64) } else { (w as f64 / tw as f64).max(h as f64 / th as f64) };
            (k, k, (w as f64 - tw as f64 * k) * 0.5, (h as f64 - th as f64 * k) * 0.5)
        }
    };
    let scale = sx_scale.max(sy_scale);
    let filter = match s.resample {
        Resample::Auto if (sx_scale - 1.0).abs() < 1e-9 && (sy_scale - 1.0).abs() < 1e-9 && ox == 0.0 && oy == 0.0 => Resample::Nearest,
        Resample::Auto if scale > 1.0 => Resample::Area,
        Resample::Auto => Resample::Bicubic,
        f => f,
    };
    rep.filter = Some(filter);
    rep.resampled = !(tw == w && th == h && ox == 0.0 && oy == 0.0);
    let at = |x: i64, y: i64| -> Option<f64> {
        if x < 0 || y < 0 || x >= w as i64 || y >= h as i64 {
            return None;
        }
        let v = elev[y as usize * w + x as usize];
        v.is_finite().then_some(v)
    };
    let clampat = |x: i64, y: i64| at(x.clamp(0, w as i64 - 1), y.clamp(0, h as i64 - 1));
    let mut out = vec![0.0f32; tw * th];
    let mut out_ok = vec![true; tw * th];
    let mut padded = 0u64;
    for j in 0..th {
        for i in 0..tw {
            // Source continuous coordinate of the target cell centre (pixel centres at integers).
            let fx = ox + (i as f64 + 0.5) * sx_scale - 0.5;
            let fy = oy + (j as f64 + 0.5) * sy_scale - 0.5;
            if fx < -0.5 || fy < -0.5 || fx > w as f64 - 0.5 || fy > h as f64 - 0.5 {
                padded += 1;
                out[j * tw + i] = s.output_min;
                continue;
            }
            let v = match filter {
                Resample::Nearest | Resample::Auto => clampat(fx.round() as i64, fy.round() as i64),
                Resample::Bilinear => {
                    let (x0, y0) = (fx.floor(), fy.floor());
                    let (u, t) = (fx - x0, fy - y0);
                    let (x0, y0) = (x0 as i64, y0 as i64);
                    let mut acc = (0.0, 0.0);
                    for (dx, dy, wgt) in [(0, 0, (1.0 - u) * (1.0 - t)), (1, 0, u * (1.0 - t)), (0, 1, (1.0 - u) * t), (1, 1, u * t)] {
                        if let Some(v) = clampat(x0 + dx, y0 + dy) {
                            acc.0 += v * wgt;
                            acc.1 += wgt;
                        }
                    }
                    (acc.1 > 1e-12).then(|| acc.0 / acc.1)
                }
                Resample::Bicubic => {
                    let (x0, y0) = (fx.floor(), fy.floor());
                    let (wx, wy) = (cubic(fx - x0), cubic(fy - y0));
                    let (x0, y0) = (x0 as i64, y0 as i64);
                    let mut acc = (0.0, 0.0);
                    for (b, wyb) in wy.iter().enumerate() {
                        for (a, wxa) in wx.iter().enumerate() {
                            if let Some(v) = clampat(x0 + a as i64 - 1, y0 + b as i64 - 1) {
                                acc.0 += v * wxa * wyb;
                                acc.1 += wxa * wyb;
                            }
                        }
                    }
                    (acc.1.abs() > 1e-12).then(|| acc.0 / acc.1)
                }
                Resample::Area => {
                    // Average source pixels whose centres fall inside the target cell footprint.
                    let (x0, x1) = (ox + i as f64 * sx_scale - 0.5, ox + (i + 1) as f64 * sx_scale - 0.5);
                    let (y0, y1) = (oy + j as f64 * sy_scale - 0.5, oy + (j + 1) as f64 * sy_scale - 0.5);
                    let (xa, xb) = (x0.ceil().max(0.0) as i64, (x1.ceil() as i64 - 1).min(w as i64 - 1));
                    let (ya, yb) = (y0.ceil().max(0.0) as i64, (y1.ceil() as i64 - 1).min(h as i64 - 1));
                    let mut acc = (0.0, 0usize);
                    for y in ya..=yb.max(ya) {
                        for x in xa..=xb.max(xa) {
                            if let Some(v) = at(x, y) {
                                acc.0 += v;
                                acc.1 += 1;
                            }
                        }
                    }
                    if acc.1 > 0 { Some(acc.0 / acc.1 as f64) } else { clampat(fx.round() as i64, fy.round() as i64) }
                }
            };
            match v {
                Some(v) => out[j * tw + i] = v as f32,
                None => out_ok[j * tw + i] = false,
            }
        }
    }
    rep.padded_samples = padded;
    // Fill policy and any remaining gaps.
    let gaps = out_ok.iter().filter(|g| !**g).count();
    if gaps > 0 {
        if s.nodata_policy == NoDataPolicy::Fill {
            for (v, g) in out.iter_mut().zip(out_ok.iter_mut()) {
                if !*g {
                    *v = s.fill_value;
                    *g = true;
                }
            }
        } else {
            let mut ve: Vec<f64> = out.iter().map(|v| *v as f64).collect();
            interpolate(&mut ve, &mut out_ok, tw, th);
            for (o, v) in out.iter_mut().zip(ve) {
                *o = v as f32;
            }
        }
    }
    // Mask resampled from source validity (nearest; hard edge).
    let mask = valid_mask.map(|vm| {
        let mut m = vec![1.0f32; tw * th];
        for j in 0..th {
            for i in 0..tw {
                let fx = (ox + (i as f64 + 0.5) * sx_scale - 0.5).round().clamp(0.0, (w - 1) as f64) as usize;
                let fy = (oy + (j as f64 + 0.5) * sy_scale - 0.5).round().clamp(0.0, (h - 1) as f64) as usize;
                if !vm[fy * w + fx] {
                    m[j * tw + i] = 0.0;
                }
            }
        }
        m
    });
    rep.masked_samples = mask.as_ref().map_or(0, |m| m.iter().filter(|v| **v == 0.0).count() as u64);
    // 7. Clamp and finite check.
    for v in &mut out {
        *v = if v.is_finite() { v.clamp(-MAX_ABS_COORD, MAX_ABS_COORD) } else { s.output_min };
    }
    // Warnings.
    if src.is_lossy() {
        rep.warnings.push("Lossy JPEG source: compression artefacts are imported as elevation noise.".into());
    }
    if let Some(q) = rep.quantization_step {
        if src.sample_type.bits() <= 8 && q > 0.1 {
            rep.warnings.push(format!("Low precision: 8-bit source gives {q:.3}-stud elevation steps (terracing). Prefer 16-bit or float sources."));
        }
    }
    if rep.constant_source {
        rep.warnings.push("The selected source range is constant; every sample maps to the output minimum.".into());
    }
    if rep.clipped_low + rep.clipped_high > 0 {
        rep.warnings.push(format!("{} samples below and {} above the source range are clipped.", rep.clipped_low, rep.clipped_high));
    }
    if rep.resampled {
        rep.warnings.push(format!("Resampled {}×{} → {}×{} with {:?}.", w, h, tw, th, filter));
    }
    if padded > 0 {
        rep.warnings.push(format!("{padded} samples outside the source are padded at the output minimum."));
    }
    if invalid > 0 {
        rep.warnings.push(format!("{invalid} invalid/no-data source samples handled by {:?}.", s.nodata_policy));
    }
    if s.interpretation == Interpretation::Absolute && src.sample_type == SampleType::U8 {
        rep.warnings.push("Absolute interpretation of 8-bit data: elevation equals the raw byte value times scale.".into());
    }
    let heights = Heightfield::from_raw(spec, out).map_err(|e| e.to_string())?;
    Ok(ImportResult { heights, mask, report: rep })
}

/// World corner where source pixel (0, 0) (the file's first stored pixel) lands: (max X?, max Z?).
pub fn source_origin_corner(src: &SourceImage, s: &ImportSettings) -> (bool, bool) {
    let o = Orient::new(src, s);
    let (w, h) = (o.w, o.h);
    for (i, j, mx, mz) in [(0, 0, false, false), (w - 1, 0, true, false), (0, h - 1, false, true), (w - 1, h - 1, true, true)] {
        if o.src_index(i, j) == 0 {
            return (mx, mz);
        }
    }
    (false, false)
}

/// Downsampled view of the selected channel as stored in the file (row 0 at the top), for previews.
/// Returns (width, height, values in 0..1 or NaN for invalid).
pub fn source_thumbnail(src: &SourceImage, s: &ImportSettings, max_side: u32) -> (u32, u32, Vec<f32>) {
    let (vals, ok, _) = selected(src, s);
    let k = (src.width.max(src.height) as f32 / max_side as f32).max(1.0);
    let (tw, th) = (((src.width as f32 / k) as u32).max(1), ((src.height as f32 / k) as u32).max(1));
    let (lo, hi) = vals.iter().zip(&ok).filter(|(_, g)| **g).fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), (v, _)| (a.min(*v), b.max(*v)));
    let span = if hi > lo { hi - lo } else { 1.0 };
    let mut out = Vec::with_capacity((tw * th) as usize);
    for y in 0..th {
        for x in 0..tw {
            let sx = ((x as f32 + 0.5) * k) as usize;
            let sy = ((y as f32 + 0.5) * k) as usize;
            let i = sy.min(src.height as usize - 1) * src.width as usize + sx.min(src.width as usize - 1);
            out.push(if ok[i] { ((vals[i] - lo) / span) as f32 } else { f32::NAN });
        }
    }
    (tw, th, out)
}

/// Target grid that fits within `max_side` samples, preserving the settings' aspect (for previews).
pub fn preview_spec(s: &ImportSettings, max_side: u32) -> Result<TerrainSpec, String> {
    let k = (s.columns.max(s.rows) as f32 / max_side as f32).max(1.0);
    let (c, r) = (((s.columns as f32 / k).round() as u32).max(2), ((s.rows as f32 / k).round() as u32).max(2));
    let spacing = s.spacing * s.columns as f32 / c as f32;
    let mut spec = TerrainSpec { columns: c, rows: r, spacing: spacing.clamp(0.25, 64.0), origin: [0.0; 3] };
    spec.origin = [-(c as f32) * spec.spacing * 0.5, 0.0, -(r as f32) * spec.spacing * 0.5];
    spec.validate().map_err(|e| e.to_string())?;
    Ok(spec)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode::tests::{H, W, fixture_value};
    use crate::decode::{Channel, Samples, SourceFormat};

    fn src16() -> SourceImage {
        let data: Vec<f32> = (0..H).flat_map(|j| (0..W).map(move |i| (fixture_value(i, j, W, H) * 256.0).round() as f32)).collect();
        SourceImage {
            format: SourceFormat::Png,
            file_name: "f.png".into(),
            file_bytes: 0,
            file_crc32: 0,
            width: W,
            height: H,
            sample_type: SampleType::U16,
            channels: vec![Channel { name: "Gray".into(), data: Samples::F32(data) }],
            nodata: None,
            geo: None,
            notes: vec![],
        }
    }

    #[test]
    fn height_blends() {
        let (imp, cur) = ([10.0, 2.0], [4.0, 6.0]);
        let d = |b| blend_delta(b, &imp, &cur);
        assert_eq!(d(HeightBlend::Add), vec![10.0, 2.0]);
        assert_eq!(d(HeightBlend::SetTerrain), vec![6.0, -4.0]);
        assert_eq!(d(HeightBlend::Max), vec![6.0, 0.0]);
        assert_eq!(d(HeightBlend::Min), vec![0.0, -4.0]);
        assert_eq!(d(HeightBlend::Average), vec![3.0, -2.0]);
        assert!(HeightBlend::Max.is_pro() && !HeightBlend::SetTerrain.is_pro());
    }

    #[test]
    fn mask_from_image_maps_black_to_0_and_white_to_1_on_the_project_grid() {
        // 8-bit 4 × 2: left half black, right half white; row 0 = min Z.
        let data = vec![0.0, 0.0, 255.0, 255.0, 0.0, 128.0, 255.0, 255.0];
        let src = SourceImage {
            format: SourceFormat::Png,
            file_name: "m.png".into(),
            file_bytes: 0,
            file_crc32: 0,
            width: 4,
            height: 2,
            sample_type: SampleType::U8,
            channels: vec![Channel { name: "Gray".into(), data: Samples::F32(data) }],
            nodata: None,
            geo: None,
            notes: vec![],
        };
        let same = TerrainSpec::from_footprint(16.0, 8.0, 4.0).unwrap();
        let m = mask_from_image(&src, same).unwrap();
        assert_eq!((m[0], m[3], m[7]), (0.0, 1.0, 1.0));
        assert!((m[5] - 128.0 / 255.0).abs() < 1e-3, "grey keeps its level (no stretch)");
        let big = TerrainSpec::from_footprint(64.0, 32.0, 4.0).unwrap(); // resampled to 16 × 8
        let m = mask_from_image(&src, big).unwrap();
        assert_eq!(m.len(), 128);
        assert!(m[0] < 0.05 && m[15] > 0.95 && m.iter().all(|v| (0.0..=1.0).contains(v)));
    }

    fn absolute(src: &SourceImage) -> ImportSettings {
        let mut s = ImportSettings::suggest(src);
        s.interpretation = Interpretation::Absolute;
        s.absolute_scale = 1.0 / 256.0;
        s
    }

    fn corners(h: &Heightfield) -> [f32; 4] {
        let s = h.spec();
        [h.get(0, 0), h.get(s.columns - 1, 0), h.get(0, s.rows - 1), h.get(s.columns - 1, s.rows - 1)]
    }

    #[test]
    fn identity_import_is_exact_and_oriented() {
        let src = src16();
        let r = run(&src, &absolute(&src), None, false).unwrap();
        assert_eq!(corners(&r.heights), [10.0, 40.0, 80.0, 160.0], "row 0 = min Z, column 0 = min X");
        assert_eq!(r.heights.get(W / 2, H / 2), 99.5);
        assert!(!r.report.resampled);
        assert_eq!(r.report.quantization_step, Some(1.0 / 256.0), "16-bit precision kept");
    }

    #[test]
    fn rotation_flips_and_row_order() {
        let src = src16();
        let base = absolute(&src);
        let run_with = |f: &dyn Fn(&mut ImportSettings)| {
            let mut s = base.clone();
            f(&mut s);
            let (c, r) = s.oriented_size(&src);
            s.columns = c;
            s.rows = r;
            corners(&run(&src, &s, None, false).unwrap().heights)
        };
        assert_eq!(run_with(&|s| s.rotation = 90), [80.0, 10.0, 160.0, 40.0], "90° clockwise");
        assert_eq!(run_with(&|s| s.rotation = 180), [160.0, 80.0, 40.0, 10.0]);
        assert_eq!(run_with(&|s| s.rotation = 270), [40.0, 160.0, 10.0, 80.0]);
        assert_eq!(run_with(&|s| s.flip_x = true), [40.0, 10.0, 160.0, 80.0]);
        assert_eq!(run_with(&|s| s.flip_z = true), [80.0, 160.0, 10.0, 40.0]);
        assert_eq!(run_with(&|s| s.row_order = RowOrder::TopIsMaxZ), [80.0, 160.0, 10.0, 40.0]);
    }

    #[test]
    fn normalized_mapping_and_constant_source() {
        let src = src16();
        let mut s = ImportSettings::suggest(&src);
        s.output_min = -10.0;
        s.output_max = 290.0;
        let r = run(&src, &s, None, false).unwrap();
        let c = corners(&r.heights);
        assert!((c[0] + 10.0).abs() < 1e-4 && (c[3] - 290.0).abs() < 1e-4, "data range maps to output range: {c:?}");
        let mut flat = src.clone();
        flat.channels[0].data = Samples::F32(vec![500.0; (W * H) as usize]);
        let s = ImportSettings::suggest(&flat);
        let r = run(&flat, &s, None, false).unwrap();
        assert!(r.report.constant_source && r.heights.heights().iter().all(|v| *v == s.output_min));
    }

    #[test]
    fn resampling_filters_and_fit() {
        let src = src16();
        for f in [Resample::Nearest, Resample::Bilinear, Resample::Bicubic, Resample::Area, Resample::Auto] {
            let mut s = absolute(&src);
            s.resample = f;
            s.columns = 32;
            s.rows = 24;
            s.spacing = 8.0;
            let r = run(&src, &s, None, false).unwrap();
            assert!(r.report.resampled);
            let c = corners(&r.heights);
            assert!(c[0] < c[1] && c[1] < c[2] && c[2] < c[3], "{f:?} keeps orientation {c:?}");
            assert!(r.heights.heights().iter().all(|v| v.is_finite()));
        }
        let mut s = absolute(&src);
        s.fit = FitMode::Pad;
        s.columns = 64;
        s.rows = 64;
        let r = run(&src, &s, None, false).unwrap();
        assert!(r.report.padded_samples > 0);
        s.fit = FitMode::Crop;
        let r = run(&src, &s, None, false).unwrap();
        assert_eq!(r.report.padded_samples, 0);
    }

    #[test]
    fn area_filter_does_not_alias_a_checkerboard() {
        let mut src = src16();
        let data: Vec<f32> = (0..H).flat_map(|j| (0..W).map(move |i| if (i + j) % 2 == 0 { 0.0 } else { 256.0 })).collect();
        src.channels[0].data = Samples::F32(data);
        let mut s = absolute(&src);
        s.resample = Resample::Area;
        s.columns = 16;
        s.rows = 12;
        let r = run(&src, &s, None, false).unwrap();
        assert!(r.heights.heights().iter().all(|v| (v - 0.5).abs() < 1e-6), "4×4 area average of a checkerboard is its mean");
    }

    #[test]
    fn nodata_policies() {
        let mut src = src16();
        if let Samples::F32(d) = &mut src.channels[0].data {
            for k in 0..200 {
                d[k + 500] = 65535.0;
            }
            d[0] = f32::NAN;
        }
        let mut s = absolute(&src);
        s.nodata_value = Some(65535.0);
        s.nodata_policy = NoDataPolicy::Reject;
        assert!(run(&src, &s, None, false).unwrap_err().contains("201"));
        for p in [NoDataPolicy::Fill, NoDataPolicy::Interpolate, NoDataPolicy::Clamp] {
            s.nodata_policy = p;
            s.fill_value = -3.0;
            let r = run(&src, &s, None, false).unwrap();
            assert!(r.heights.heights().iter().all(|v| v.is_finite() && *v < 200.0), "{p:?}");
            if p == NoDataPolicy::Fill {
                assert_eq!(r.heights.get(0, 0), -3.0);
            }
        }
        s.nodata_policy = NoDataPolicy::PreserveMask;
        assert!(run(&src, &s, None, false).is_err(), "mask only for layers");
        let r = run(&src, &s, None, true).unwrap();
        assert_eq!(r.report.masked_samples, 201);
        // Transparent pixels are no-data, never zero.
        let mut rgba = src16();
        rgba.channels.push(Channel { name: "A".into(), data: Samples::F32((0..W * H).map(|k| if k == 5 { 0.0 } else { 255.0 }).collect()) });
        let s = absolute(&rgba);
        assert_eq!(stats(&rgba, &s).nodata, 1);
    }

    #[test]
    fn luminance_is_rec709() {
        let n = (W * H) as usize;
        let mut src = src16();
        src.channels = vec![
            Channel { name: "R".into(), data: Samples::F32(vec![100.0; n]) },
            Channel { name: "G".into(), data: Samples::F32(vec![200.0; n]) },
            Channel { name: "B".into(), data: Samples::F32(vec![50.0; n]) },
        ];
        let mut s = ImportSettings::suggest(&src);
        s.channel = ChannelSel::Luminance;
        s.interpretation = Interpretation::Absolute;
        s.absolute_scale = 1.0;
        let r = run(&src, &s, None, false).unwrap();
        assert!((r.heights.get(3, 3) as f64 - (0.2126 * 100.0 + 0.7152 * 200.0 + 0.0722 * 50.0)).abs() < 1e-3);
    }

    #[test]
    fn source_origin_corner_follows_orientation() {
        let src = src16();
        let mut s = absolute(&src);
        assert_eq!(source_origin_corner(&src, &s), (false, false));
        s.rotation = 90;
        assert_eq!(source_origin_corner(&src, &s), (true, false));
        s.rotation = 0;
        s.row_order = RowOrder::TopIsMaxZ;
        assert_eq!(source_origin_corner(&src, &s), (false, true));
        let (w, h, v) = source_thumbnail(&src, &s, 16);
        assert_eq!((w, h, v.len()), (16, 12, 192));
    }

    #[test]
    fn preview_and_target_grid_agree_when_matching() {
        let src = src16();
        let s = absolute(&src);
        let full = run(&src, &s, None, false).unwrap();
        let spec = *full.heights.spec();
        let layer = run(&src, &s, Some(spec), true).unwrap();
        assert_eq!(full.heights.heights(), layer.heights.heights(), "new project and layer import map identically");
        let p = preview_spec(&s, 32).unwrap();
        assert!(p.columns <= 32 && p.rows <= 32);
    }
}
