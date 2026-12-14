//! Authoritative float32 heightfield and its world-space conventions.
//!
//! Conventions (also written into project files and export metadata):
//! - World units are studs. +Y is up. Columns run along +X, rows along +Z.
//! - Sample `(column i, row j)` is a *cell-centre* sample: it sits at
//!   `origin.x + (i + 0.5) * spacing`, `origin.z + (j + 0.5) * spacing`,
//!   so the footprint is `columns * spacing` by `rows * spacing`.
//! - World elevation of a sample is `origin.y + height`.
//! - Storage is row-major: index = `j * columns + i`.
//!
//! A heightfield holds exactly one elevation per horizontal position; caves
//! and overhangs need separate mesh geometry and are never stored here.

use std::fmt;

/// Prototype allocation guard, not an edition limit.
/// shortcut: one contiguous raster; raise together with tiled storage.
/// Matches Roblox's largest heightmap import (4096 × 4096 px = 16,384 × 16,384 studs at 4 studs) and the package limit.
pub const MAX_SAMPLES_PER_AXIS: u32 = 4096;
pub const MIN_SAMPLES_PER_AXIS: u32 = 2;
pub const MIN_SPACING: f32 = 0.25;
pub const MAX_SPACING: f32 = 64.0;
/// Largest accepted absolute height or origin coordinate, in studs.
pub const MAX_ABS_COORD: f32 = 1.0e6;

#[derive(Clone, Debug, PartialEq)]
pub enum TerrainError {
    InvalidDimensions(String),
    InvalidSpacing(f32),
    InvalidOrigin,
    NonFiniteHeight { index: usize },
    HeightOutOfRange { index: usize, value: f32 },
    LengthMismatch { expected: usize, actual: usize },
}

impl fmt::Display for TerrainError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidDimensions(msg) => write!(f, "invalid terrain dimensions: {msg}"),
            Self::InvalidSpacing(s) => write!(
                f,
                "sample spacing {s} is outside {MIN_SPACING}..={MAX_SPACING} studs"
            ),
            Self::InvalidOrigin => write!(f, "terrain origin must be finite and within ±{MAX_ABS_COORD} studs"),
            Self::NonFiniteHeight { index } => write!(f, "height sample {index} is not a finite number"),
            Self::HeightOutOfRange { index, value } => {
                write!(f, "height sample {index} = {value} exceeds ±{MAX_ABS_COORD} studs")
            }
            Self::LengthMismatch { expected, actual } => {
                write!(f, "raster holds {actual} samples, expected {expected}")
            }
        }
    }
}

impl std::error::Error for TerrainError {}

/// Raster dimensions and placement in world space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerrainSpec {
    /// Samples along +X.
    pub columns: u32,
    /// Samples along +Z.
    pub rows: u32,
    /// Studs between adjacent sample centres (equal along X and Z).
    pub spacing: f32,
    /// World position of the min-X/min-Z footprint corner; `origin[1]` is the elevation datum.
    pub origin: [f32; 3],
}

impl TerrainSpec {
    /// Builds a spec from a footprint in studs, centred on the world origin.
    /// The footprint must be a whole number of samples.
    pub fn from_footprint(width_studs: f32, length_studs: f32, spacing: f32) -> Result<Self, TerrainError> {
        if !spacing.is_finite() || !(MIN_SPACING..=MAX_SPACING).contains(&spacing) {
            return Err(TerrainError::InvalidSpacing(spacing));
        }
        let samples = |studs: f32, axis: &str| -> Result<u32, TerrainError> {
            if !studs.is_finite() || studs <= 0.0 {
                return Err(TerrainError::InvalidDimensions(format!("{axis} must be a positive number of studs")));
            }
            let n = studs / spacing;
            if (n - n.round()).abs() > 1e-3 {
                return Err(TerrainError::InvalidDimensions(format!(
                    "{axis} {studs} studs is not a whole multiple of the {spacing}-stud spacing"
                )));
            }
            Ok(n.round() as u32)
        };
        let columns = samples(width_studs, "width")?;
        let rows = samples(length_studs, "length")?;
        let spec = Self {
            columns,
            rows,
            spacing,
            origin: [-(columns as f32) * spacing * 0.5, 0.0, -(rows as f32) * spacing * 0.5],
        };
        spec.validate()?;
        Ok(spec)
    }

    pub fn validate(&self) -> Result<(), TerrainError> {
        for (axis, n) in [("columns", self.columns), ("rows", self.rows)] {
            if !(MIN_SAMPLES_PER_AXIS..=MAX_SAMPLES_PER_AXIS).contains(&n) {
                return Err(TerrainError::InvalidDimensions(format!(
                    "{axis} = {n} samples; this prototype accepts {MIN_SAMPLES_PER_AXIS}..={MAX_SAMPLES_PER_AXIS}"
                )));
            }
        }
        if !self.spacing.is_finite() || !(MIN_SPACING..=MAX_SPACING).contains(&self.spacing) {
            return Err(TerrainError::InvalidSpacing(self.spacing));
        }
        if self.origin.iter().any(|v| !v.is_finite() || v.abs() > MAX_ABS_COORD) {
            return Err(TerrainError::InvalidOrigin);
        }
        Ok(())
    }

    pub fn sample_count(&self) -> usize {
        self.columns as usize * self.rows as usize
    }

    /// Footprint (X, Z) in studs.
    pub fn footprint(&self) -> (f32, f32) {
        (self.columns as f32 * self.spacing, self.rows as f32 * self.spacing)
    }

    /// World (x, z) of a sample centre.
    pub fn sample_xz(&self, i: u32, j: u32) -> (f32, f32) {
        (
            self.origin[0] + (i as f32 + 0.5) * self.spacing,
            self.origin[2] + (j as f32 + 0.5) * self.spacing,
        )
    }

    /// Continuous grid coordinates (column, row) of a world (x, z); sample centres are integers.
    pub fn world_to_grid(&self, x: f32, z: f32) -> (f32, f32) {
        (
            (x - self.origin[0]) / self.spacing - 0.5,
            (z - self.origin[2]) / self.spacing - 0.5,
        )
    }

    pub fn full_rect(&self) -> Rect {
        Rect { x0: 0, y0: 0, x1: self.columns, y1: self.rows }
    }
}

/// Half-open rectangle of sample indices: columns `x0..x1`, rows `y0..y1`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x0: u32,
    pub y0: u32,
    pub x1: u32,
    pub y1: u32,
}

impl Rect {
    pub fn is_empty(&self) -> bool {
        self.x0 >= self.x1 || self.y0 >= self.y1
    }
    pub fn width(&self) -> u32 {
        self.x1.saturating_sub(self.x0)
    }
    pub fn height(&self) -> u32 {
        self.y1.saturating_sub(self.y0)
    }
    pub fn union(self, o: Rect) -> Rect {
        if self.is_empty() {
            return o;
        }
        if o.is_empty() {
            return self;
        }
        Rect { x0: self.x0.min(o.x0), y0: self.y0.min(o.y0), x1: self.x1.max(o.x1), y1: self.y1.max(o.y1) }
    }
    pub fn intersect(self, o: Rect) -> Rect {
        Rect { x0: self.x0.max(o.x0), y0: self.y0.max(o.y0), x1: self.x1.min(o.x1), y1: self.y1.min(o.y1) }
    }
}

pub fn union_opt(a: Option<Rect>, b: Rect) -> Option<Rect> {
    Some(a.map_or(b, |a| a.union(b)))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Heightfield {
    spec: TerrainSpec,
    heights: Vec<f32>,
}

impl Heightfield {
    pub fn flat(spec: TerrainSpec, height: f32) -> Result<Self, TerrainError> {
        spec.validate()?;
        check_height(0, height)?;
        Ok(Self { heights: vec![height; spec.sample_count()], spec })
    }

    /// Wraps an existing raster after validating its length and every value.
    pub fn from_raw(spec: TerrainSpec, heights: Vec<f32>) -> Result<Self, TerrainError> {
        spec.validate()?;
        if heights.len() != spec.sample_count() {
            return Err(TerrainError::LengthMismatch { expected: spec.sample_count(), actual: heights.len() });
        }
        for (i, &h) in heights.iter().enumerate() {
            check_height(i, h)?;
        }
        Ok(Self { spec, heights })
    }

    pub fn spec(&self) -> &TerrainSpec {
        &self.spec
    }
    pub fn heights(&self) -> &[f32] {
        &self.heights
    }
    pub fn heights_mut(&mut self) -> &mut [f32] {
        &mut self.heights
    }
    pub fn index(&self, i: u32, j: u32) -> usize {
        j as usize * self.spec.columns as usize + i as usize
    }
    pub fn get(&self, i: u32, j: u32) -> f32 {
        self.heights[self.index(i, j)]
    }

    pub fn min_max(&self) -> (f32, f32) {
        self.heights.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &h| (lo.min(h), hi.max(h)))
    }

    /// Height (relative to the datum) on the rendered triangulated surface, or
    /// `None` outside the hull of sample centres. Each cell is split along the
    /// diagonal from (i, j) to (i+1, j+1), matching the renderer's index buffer.
    pub fn surface_height(&self, x: f32, z: f32) -> Option<f32> {
        let (gx, gz) = self.spec.world_to_grid(x, z);
        let maxx = (self.spec.columns - 1) as f32;
        let maxz = (self.spec.rows - 1) as f32;
        if !(gx >= 0.0 && gz >= 0.0 && gx <= maxx && gz <= maxz) {
            return None;
        }
        let i = (gx.floor() as u32).min(self.spec.columns - 2);
        let j = (gz.floor() as u32).min(self.spec.rows - 2);
        let (u, v) = (gx - i as f32, gz - j as f32);
        let a = self.get(i, j);
        let b = self.get(i + 1, j);
        let c = self.get(i + 1, j + 1);
        let d = self.get(i, j + 1);
        Some(if u >= v { a + u * (b - a) + v * (c - b) } else { a + v * (d - a) + u * (c - d) })
    }

    /// Writes values for `rect` (row-major within the rect).
    pub fn write_rect(&mut self, rect: Rect, values: &[f32]) {
        let w = rect.width() as usize;
        for (r, j) in (rect.y0..rect.y1).enumerate() {
            let start = self.index(rect.x0, j);
            self.heights[start..start + w].copy_from_slice(&values[r * w..(r + 1) * w]);
        }
    }

    /// Copies values for `rect` (row-major within the rect).
    pub fn read_rect(&self, rect: Rect) -> Vec<f32> {
        let w = rect.width() as usize;
        let mut out = Vec::with_capacity(w * rect.height() as usize);
        for j in rect.y0..rect.y1 {
            let start = self.index(rect.x0, j);
            out.extend_from_slice(&self.heights[start..start + w]);
        }
        out
    }
}

pub fn check_height(index: usize, h: f32) -> Result<(), TerrainError> {
    if !h.is_finite() {
        return Err(TerrainError::NonFiniteHeight { index });
    }
    if h.abs() > MAX_ABS_COORD {
        return Err(TerrainError::HeightOutOfRange { index, value: h });
    }
    Ok(())
}

/// Asymmetric orientation fixture: four distinct corner heights blended
/// bilinearly, plus a ramp rising toward +X across the middle third of the rows.
/// Corners: (min X, min Z) = 10, (max X, min Z) = 40, (min X, max Z) = 80, (max X, max Z) = 160.
pub fn asymmetric_fixture(spec: TerrainSpec) -> Result<Heightfield, TerrainError> {
    const CORNERS: [f32; 4] = FIXTURE_CORNERS;
    spec.validate()?;
    let (cw, rw) = ((spec.columns - 1) as f32, (spec.rows - 1) as f32);
    let mut heights = Vec::with_capacity(spec.sample_count());
    for j in 0..spec.rows {
        for i in 0..spec.columns {
            let (u, v) = (i as f32 / cw, j as f32 / rw);
            let base = CORNERS[0] * (1.0 - u) * (1.0 - v)
                + CORNERS[1] * u * (1.0 - v)
                + CORNERS[2] * (1.0 - u) * v
                + CORNERS[3] * u * v;
            let ramp = if (1.0 / 3.0..=2.0 / 3.0).contains(&v) && (0.25..=0.75).contains(&u) {
                (u - 0.25) * 2.0 * 30.0
            } else {
                0.0
            };
            heights.push(base + ramp);
        }
    }
    Heightfield::from_raw(spec, heights)
}

pub const FIXTURE_CORNERS: [f32; 4] = [10.0, 40.0, 80.0, 160.0];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn footprint_validation() {
        let s = TerrainSpec::from_footprint(1024.0, 512.0, 4.0).unwrap();
        assert_eq!((s.columns, s.rows), (256, 128));
        assert_eq!(s.footprint(), (1024.0, 512.0));
        assert_eq!(s.origin, [-512.0, 0.0, -256.0]);
        assert!(TerrainSpec::from_footprint(1023.0, 512.0, 4.0).is_err(), "non-multiple");
        assert!(TerrainSpec::from_footprint(-4.0, 512.0, 4.0).is_err());
        assert!(TerrainSpec::from_footprint(f32::NAN, 512.0, 4.0).is_err());
        assert!(TerrainSpec::from_footprint(512.0, 512.0, 0.0).is_err());
        assert!(TerrainSpec::from_footprint(512.0, 512.0, f32::INFINITY).is_err());
        assert!(TerrainSpec::from_footprint(4.0, 512.0, 4.0).is_err(), "1 sample is too few");
        assert!(TerrainSpec::from_footprint(4.0 * 4096.0, 4.0 * 4096.0, 4.0).is_ok(), "Roblox-size terrain (16,384 studs)");
        assert!(TerrainSpec::from_footprint(4.0 * 4097.0, 512.0, 4.0).is_err(), "excessive allocation");
    }

    #[test]
    fn rejects_bad_rasters() {
        let s = TerrainSpec::from_footprint(16.0, 16.0, 4.0).unwrap();
        assert!(matches!(Heightfield::from_raw(s, vec![0.0; 15]), Err(TerrainError::LengthMismatch { .. })));
        let mut v = vec![0.0; 16];
        v[3] = f32::NAN;
        assert_eq!(Heightfield::from_raw(s, v), Err(TerrainError::NonFiniteHeight { index: 3 }));
        assert!(Heightfield::flat(s, f32::INFINITY).is_err());
    }

    #[test]
    fn fixture_corners_are_distinct_and_oriented() {
        let s = TerrainSpec::from_footprint(64.0, 32.0, 4.0).unwrap();
        let f = asymmetric_fixture(s).unwrap();
        assert_eq!(f.get(0, 0), FIXTURE_CORNERS[0]);
        assert_eq!(f.get(s.columns - 1, 0), FIXTURE_CORNERS[1]);
        assert_eq!(f.get(0, s.rows - 1), FIXTURE_CORNERS[2]);
        assert_eq!(f.get(s.columns - 1, s.rows - 1), FIXTURE_CORNERS[3]);
    }

    #[test]
    fn surface_height_matches_samples() {
        let s = TerrainSpec::from_footprint(64.0, 32.0, 4.0).unwrap();
        let f = asymmetric_fixture(s).unwrap();
        let (x, z) = s.sample_xz(5, 3);
        assert!((f.surface_height(x, z).unwrap() - f.get(5, 3)).abs() < 1e-4);
        assert!(f.surface_height(s.origin[0], s.origin[2]).is_none(), "outside sample hull");
    }
}
