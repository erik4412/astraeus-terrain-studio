//! 16-bit grayscale PNG heightmap export with an explicit elevation interval
//! and a JSON sidecar that records every convention needed to import it.
//!
//! Encoding: `value = round(clamp((h - min) / (max - min), 0, 1) * 65535)`.
//! Image row 0 is the min-Z edge of the terrain; image column 0 is the min-X edge.

use std::path::Path;

use astraeus_core::{Heightfield, heightfield::MAX_ABS_COORD};
use serde::Serialize;

use crate::format::{ProjectError, save_bytes_atomically};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExportSettings {
    /// Elevation (relative to the datum) encoded as 0.
    pub min_height: f32,
    /// Elevation encoded as 65535.
    pub max_height: f32,
}

impl ExportSettings {
    /// Data range, widened to at least 1 stud so a flat terrain still exports.
    pub fn from_data(field: &Heightfield) -> Self {
        let (lo, hi) = field.min_max();
        if hi - lo < 1.0 {
            let mid = (lo + hi) * 0.5;
            return Self { min_height: mid - 0.5, max_height: mid + 0.5 };
        }
        Self { min_height: lo, max_height: hi }
    }
    pub fn validate(&self) -> Result<(), String> {
        let ok = |v: f32| v.is_finite() && v.abs() <= MAX_ABS_COORD;
        if !ok(self.min_height) || !ok(self.max_height) {
            return Err("elevation range must be finite numbers".into());
        }
        if self.max_height <= self.min_height {
            return Err("maximum elevation must be greater than minimum".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ExportReport {
    pub width_px: u32,
    pub height_px: u32,
    pub data_min: f32,
    pub data_max: f32,
    /// Samples below `min_height`, written as 0.
    pub clipped_low: u64,
    /// Samples above `max_height`, written as 65535.
    pub clipped_high: u64,
    /// Studs per code value.
    pub quantization_step: f64,
    /// Largest rounding error for unclipped samples, studs.
    pub max_quantization_error: f64,
}

pub fn encode_value(h: f32, s: &ExportSettings) -> u16 {
    let t = ((h as f64 - s.min_height as f64) / (s.max_height as f64 - s.min_height as f64)).clamp(0.0, 1.0);
    (t * 65535.0).round() as u16
}

pub fn decode_value(v: u16, s: &ExportSettings) -> f64 {
    s.min_height as f64 + v as f64 / 65535.0 * (s.max_height as f64 - s.min_height as f64)
}

pub fn analyze_export(field: &Heightfield, s: &ExportSettings) -> Result<ExportReport, String> {
    s.validate()?;
    let (data_min, data_max) = field.min_max();
    let clipped_low = field.heights().iter().filter(|&&h| h < s.min_height).count() as u64;
    let clipped_high = field.heights().iter().filter(|&&h| h > s.max_height).count() as u64;
    let step = (s.max_height as f64 - s.min_height as f64) / 65535.0;
    Ok(ExportReport {
        width_px: field.spec().columns,
        height_px: field.spec().rows,
        data_min,
        data_max,
        clipped_low,
        clipped_high,
        quantization_step: step,
        max_quantization_error: step * 0.5,
    })
}

pub fn encode_png(field: &Heightfield, s: &ExportSettings) -> Result<Vec<u8>, String> {
    let spec = field.spec();
    let mut data = Vec::with_capacity(field.heights().len() * 2);
    for &h in field.heights() {
        data.extend_from_slice(&encode_value(h, s).to_be_bytes()); // PNG samples are big-endian
    }
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, spec.columns, spec.rows);
        enc.set_color(png::ColorType::Grayscale);
        enc.set_depth(png::BitDepth::Sixteen);
        let mut w = enc.write_header().map_err(|e| e.to_string())?;
        w.write_image_data(&data).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

#[derive(Serialize)]
struct Sidecar<'a> {
    format: &'static str,
    format_version: u32,
    generator: &'static str,
    image: ImageInfo<'a>,
    terrain: TerrainInfo,
    elevation: ElevationInfo,
    report: &'a ExportReport,
    roblox: RobloxHint,
}

#[derive(Serialize)]
struct ImageInfo<'a> {
    file: &'a str,
    width_px: u32,
    height_px: u32,
    color_type: &'static str,
    bit_depth: u8,
    row_order: &'static str,
    column_order: &'static str,
}

#[derive(Serialize)]
struct TerrainInfo {
    units: &'static str,
    sample_convention: &'static str,
    studs_per_pixel: f32,
    footprint_studs: [f32; 2],
    origin_studs: [f32; 3],
    axes: [&'static str; 3],
}

#[derive(Serialize)]
struct ElevationInfo {
    min_height_studs: f32,
    max_height_studs: f32,
    world_min_y: f32,
    world_max_y: f32,
    encoding: &'static str,
}

#[derive(Serialize)]
struct RobloxHint {
    status: &'static str,
    suggested_region_size_studs: [f32; 3],
    suggested_region_center_studs: [f32; 3],
    notes: [&'static str; 4],
}

/// Writes `<path>` (PNG) and `<path>.json`; each file is replaced atomically.
pub fn export_heightmap(png_path: &Path, field: &Heightfield, s: &ExportSettings) -> Result<ExportReport, ProjectError> {
    let report = analyze_export(field, s).map_err(ProjectError::Corrupt)?;
    let png = encode_png(field, s).map_err(ProjectError::Corrupt)?;
    let spec = field.spec();
    let (fw, fl) = spec.footprint();
    let name = png_path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let sidecar = Sidecar {
        format: "astraeus-heightmap-export",
        format_version: 1,
        generator: concat!("Astraeus Terrain Studio ", env!("CARGO_PKG_VERSION")),
        image: ImageInfo {
            file: &name,
            width_px: spec.columns,
            height_px: spec.rows,
            color_type: "grayscale",
            bit_depth: 16,
            row_order: "row 0 = min Z (north, -Z) edge; rows advance toward +Z",
            column_order: "column 0 = min X edge; columns advance toward +X",
        },
        terrain: TerrainInfo {
            units: "studs",
            sample_convention: "cell-centre: pixel (c, r) is the sample at origin + ((c + 0.5) * spacing, (r + 0.5) * spacing) and covers one spacing × spacing cell",
            studs_per_pixel: spec.spacing,
            footprint_studs: [fw, fl],
            origin_studs: spec.origin,
            axes: ["+X = image right", "+Z = image down", "+Y = up (brighter = higher)"],
        },
        elevation: ElevationInfo {
            min_height_studs: s.min_height,
            max_height_studs: s.max_height,
            world_min_y: spec.origin[1] + s.min_height,
            world_max_y: spec.origin[1] + s.max_height,
            encoding: "value = round(clamp((height - min) / (max - min), 0, 1) * 65535)",
        },
        report: &report,
        roblox: RobloxHint {
            status: "UNVERIFIED - not yet imported and measured in Roblox Studio",
            suggested_region_size_studs: [fw, s.max_height - s.min_height, fl],
            suggested_region_center_studs: [
                spec.origin[0] + fw * 0.5,
                spec.origin[1] + (s.min_height + s.max_height) * 0.5,
                spec.origin[2] + fl * 0.5,
            ],
            notes: [
                "Roblox docs (create.roblox.com, read 2026-11-21): 1 heightmap pixel = 4 studs; max 4096x4096 px; .png or .jpg.",
                "Docs: region Size Y spans black to white around the region centre Y. Docs do not state accepted bit depth.",
                "Docs do not state which image edge maps to which world axis; orientation must be measured in Studio.",
                "Spacing other than 4 studs per pixel will be rescaled by Studio's 4-stud pixel rule.",
            ],
        },
    };
    let json = serde_json::to_vec_pretty(&sidecar).expect("sidecar serializes");
    let sidecar_path = png_path.with_file_name(format!("{name}.json"));
    save_bytes_atomically(png_path, &png, |_| Ok(()))?;
    save_bytes_atomically(&sidecar_path, &json, |_| Ok(()))?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use astraeus_core::TerrainSpec;
    use astraeus_core::heightfield::{FIXTURE_CORNERS, asymmetric_fixture};

    #[test]
    fn encoding_endpoints_and_clipping() {
        let s = ExportSettings { min_height: 0.0, max_height: 100.0 };
        assert_eq!(encode_value(0.0, &s), 0);
        assert_eq!(encode_value(100.0, &s), 65535);
        assert_eq!(encode_value(-5.0, &s), 0);
        assert_eq!(encode_value(500.0, &s), 65535);
        assert_eq!(encode_value(50.0, &s), 32768);
        assert!(ExportSettings { min_height: 5.0, max_height: 5.0 }.validate().is_err());
        assert!(ExportSettings { min_height: f32::NAN, max_height: 5.0 }.validate().is_err());
    }

    #[test]
    fn report_counts_clipping() {
        let f = asymmetric_fixture(TerrainSpec::from_footprint(64.0, 32.0, 4.0).unwrap()).unwrap();
        let r = analyze_export(&f, &ExportSettings { min_height: 20.0, max_height: 100.0 }).unwrap();
        assert!(r.clipped_low > 0 && r.clipped_high > 0);
        let r = analyze_export(&f, &ExportSettings::from_data(&f)).unwrap();
        assert_eq!((r.clipped_low, r.clipped_high), (0, 0));
        assert_eq!(r.data_min, FIXTURE_CORNERS[0]);
    }
}
