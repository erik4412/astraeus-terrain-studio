//! Roblox-oriented export: 16-bit grayscale heightmap PNG, matching RGB
//! material colormap PNG, versioned JSON metadata and plain-text import
//! instructions.
//!
//! Height encoding: `value = round(clamp((h − min) / (max − min), 0, 1) · 65535)`.
//! Image row 0 is the min-Z edge and column 0 the min-X edge (verified in
//! Studio, TEST-007). Colormap pixels use the exact Roblox colour key, with no
//! anti-aliasing.

use std::path::{Path, PathBuf};

use astraeus_core::material::Material;
use astraeus_core::{Heightfield, TerrainSpec, heightfield::MAX_ABS_COORD};
use serde::Serialize;

use crate::format::{ProjectError, save_bytes_atomically};

/// Roblox documents 1 heightmap pixel = 4 studs and a 4096×4096 maximum.
pub const ROBLOX_STUDS_PER_PIXEL: f32 = 4.0;
pub const ROBLOX_MAX_PIXELS: u32 = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Resolution {
    /// One pixel per terrain sample.
    Native,
    /// Resampled to 4 studs per pixel (Roblox's documented scale).
    RobloxFourStuds,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExportSettings {
    pub min_height: f32,
    pub max_height: f32,
    pub resolution: Resolution,
    pub colormap: bool,
}

impl ExportSettings {
    pub fn from_data(field: &Heightfield) -> Self {
        let (lo, hi) = field.min_max();
        let (min_height, max_height) = if hi - lo < 1.0 { ((lo + hi) * 0.5 - 0.5, (lo + hi) * 0.5 + 0.5) } else { (lo, hi) };
        Self { min_height, max_height, resolution: Resolution::RobloxFourStuds, colormap: true }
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

/// The pixels that will be written.
pub struct ExportImage {
    pub width: u32,
    pub height: u32,
    pub studs_per_pixel: f32,
    /// World position of the image's min-X/min-Z corner and datum (same origin as the terrain).
    pub origin: [f32; 3],
    pub heights: Vec<f32>,
    pub materials: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ExportReport {
    pub width_px: u32,
    pub height_px: u32,
    pub studs_per_pixel: f32,
    pub data_min: f32,
    pub data_max: f32,
    pub clipped_low: u64,
    pub clipped_high: u64,
    pub quantization_step: f64,
    pub max_quantization_error: f64,
    pub exceeds_roblox_limit: bool,
    pub materials: Vec<(String, u64)>,
}

pub fn encode_value(h: f32, s: &ExportSettings) -> u16 {
    let t = ((h as f64 - s.min_height as f64) / (s.max_height as f64 - s.min_height as f64)).clamp(0.0, 1.0);
    (t * 65535.0).round() as u16
}

pub fn decode_value(v: u16, s: &ExportSettings) -> f64 {
    s.min_height as f64 + v as f64 / 65535.0 * (s.max_height as f64 - s.min_height as f64)
}

/// Builds the export raster from the composite and resolved material indices (both full terrain).
pub fn prepare(composite: &Heightfield, materials: &[u8], s: &ExportSettings) -> Result<ExportImage, String> {
    s.validate()?;
    let spec = *composite.spec();
    if materials.len() != spec.sample_count() {
        return Err("material raster does not match the terrain".into());
    }
    match s.resolution {
        Resolution::Native => Ok(ExportImage {
            width: spec.columns,
            height: spec.rows,
            studs_per_pixel: spec.spacing,
            origin: spec.origin,
            heights: composite.heights().to_vec(),
            materials: materials.to_vec(),
        }),
        Resolution::RobloxFourStuds => {
            let (fw, fl) = spec.footprint();
            let (w, h) = ((fw / ROBLOX_STUDS_PER_PIXEL).round() as u32, (fl / ROBLOX_STUDS_PER_PIXEL).round() as u32);
            if w < 2 || h < 2 {
                return Err("terrain is too small for 4-stud pixels".into());
            }
            let mut heights = Vec::with_capacity((w * h) as usize);
            let mut mats = Vec::with_capacity((w * h) as usize);
            for py in 0..h {
                for px in 0..w {
                    let x = spec.origin[0] + (px as f32 + 0.5) * ROBLOX_STUDS_PER_PIXEL;
                    let z = spec.origin[2] + (py as f32 + 0.5) * ROBLOX_STUDS_PER_PIXEL;
                    let (gx, gz) = spec.world_to_grid(x, z);
                    heights.push(bilinear(composite, gx, gz));
                    let (ni, nj) = (gx.round().clamp(0.0, (spec.columns - 1) as f32) as u32, gz.round().clamp(0.0, (spec.rows - 1) as f32) as u32);
                    mats.push(materials[(nj * spec.columns + ni) as usize]);
                }
            }
            Ok(ExportImage { width: w, height: h, studs_per_pixel: ROBLOX_STUDS_PER_PIXEL, origin: spec.origin, heights, materials: mats })
        }
    }
}

fn bilinear(f: &Heightfield, gx: f32, gz: f32) -> f32 {
    let s = f.spec();
    let gx = gx.clamp(0.0, (s.columns - 1) as f32);
    let gz = gz.clamp(0.0, (s.rows - 1) as f32);
    let (i, j) = ((gx.floor() as u32).min(s.columns - 2), (gz.floor() as u32).min(s.rows - 2));
    let (u, v) = (gx - i as f32, gz - j as f32);
    let a = f.get(i, j) + (f.get(i + 1, j) - f.get(i, j)) * u;
    let b = f.get(i, j + 1) + (f.get(i + 1, j + 1) - f.get(i, j + 1)) * u;
    a + (b - a) * v
}

pub fn analyze(img: &ExportImage, s: &ExportSettings) -> Result<ExportReport, String> {
    s.validate()?;
    let (data_min, data_max) = img.heights.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), &h| (a.min(h), b.max(h)));
    let step = (s.max_height as f64 - s.min_height as f64) / 65535.0;
    let mut counts = [0u64; 23];
    for &m in &img.materials {
        counts[(m as usize).min(22)] += 1;
    }
    Ok(ExportReport {
        width_px: img.width,
        height_px: img.height,
        studs_per_pixel: img.studs_per_pixel,
        data_min,
        data_max,
        clipped_low: img.heights.iter().filter(|&&h| h < s.min_height).count() as u64,
        clipped_high: img.heights.iter().filter(|&&h| h > s.max_height).count() as u64,
        quantization_step: step,
        max_quantization_error: step * 0.5,
        exceeds_roblox_limit: img.width > ROBLOX_MAX_PIXELS || img.height > ROBLOX_MAX_PIXELS,
        materials: Material::ALL.iter().filter(|m| counts[m.index() as usize] > 0).map(|m| (m.enum_name().to_string(), counts[m.index() as usize])).collect(),
    })
}

pub fn encode_heightmap_png(img: &ExportImage, s: &ExportSettings) -> Result<Vec<u8>, String> {
    let mut data = Vec::with_capacity(img.heights.len() * 2);
    for &h in &img.heights {
        data.extend_from_slice(&encode_value(h, s).to_be_bytes());
    }
    png_bytes(img.width, img.height, png::ColorType::Grayscale, png::BitDepth::Sixteen, &data)
}

pub fn encode_colormap_png(img: &ExportImage) -> Result<Vec<u8>, String> {
    let mut data = Vec::with_capacity(img.materials.len() * 3);
    for &m in &img.materials {
        let mat = Material::from_index(m).unwrap_or(Material::Grass);
        data.extend_from_slice(&mat.colormap_rgb());
    }
    png_bytes(img.width, img.height, png::ColorType::Rgb, png::BitDepth::Eight, &data)
}

fn png_bytes(w: u32, h: u32, c: png::ColorType, d: png::BitDepth, data: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(c);
        enc.set_depth(d);
        let mut wr = enc.write_header().map_err(|e| e.to_string())?;
        wr.write_image_data(data).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

/// Facts about the document that the metadata and instructions report.
pub struct ExportContext {
    pub terrain: TerrainSpec,
    pub water_level: Option<f32>,
    pub layers: usize,
    pub splines: usize,
    pub meshes: usize,
    /// Free refuses projects over its limits and adds `FREE_METADATA_LINE` to the metadata.
    pub edition: astraeus_core::Edition,
}

pub struct ExportPaths {
    pub heightmap: PathBuf,
    pub colormap: Option<PathBuf>,
    pub metadata: PathBuf,
    pub instructions: PathBuf,
}

pub fn export_paths(png_path: &Path, colormap: bool) -> ExportPaths {
    let stem = png_path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "heightmap".into());
    let dir = png_path.parent().map(Path::to_path_buf).unwrap_or_default();
    let name = png_path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    ExportPaths {
        heightmap: png_path.to_path_buf(),
        colormap: colormap.then(|| dir.join(format!("{stem}_colormap.png"))),
        metadata: dir.join(format!("{name}.json")),
        instructions: dir.join(format!("{stem}_IMPORT.txt")),
    }
}

#[derive(Serialize)]
struct Metadata<'a> {
    format: &'static str,
    format_version: u32,
    generator: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    made_with: Option<&'static str>,
    image: serde_json::Value,
    terrain: serde_json::Value,
    elevation: serde_json::Value,
    water: serde_json::Value,
    report: &'a ExportReport,
    not_exported: Vec<String>,
    roblox: serde_json::Value,
}

/// Writes every export file (each replaced atomically). Returns the report.
pub fn write_export(png_path: &Path, img: &ExportImage, s: &ExportSettings, ctx: &ExportContext) -> Result<ExportReport, ProjectError> {
    ctx.edition.check_project(ctx.terrain.columns, ctx.terrain.rows, ctx.layers, ctx.splines).map_err(ProjectError::Locked)?;
    let report = analyze(img, s).map_err(ProjectError::Corrupt)?;
    let paths = export_paths(png_path, s.colormap);
    let file = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let (fw, fl) = (img.width as f32 * img.studs_per_pixel, img.height as f32 * img.studs_per_pixel);
    let o = img.origin;
    let size_y = s.max_height - s.min_height;
    let centre = [o[0] + fw * 0.5, o[1] + (s.min_height + s.max_height) * 0.5, o[2] + fl * 0.5];
    let roblox_size = [img.width as f32 * ROBLOX_STUDS_PER_PIXEL, size_y, img.height as f32 * ROBLOX_STUDS_PER_PIXEL];
    let mut not_exported = vec!["Layers, masks and splines are baked into the exported heights; they are not editable in Roblox.".to_string()];
    if ctx.meshes > 0 {
        not_exported.push(format!("{} supporting mesh object(s): meshes are not part of heightmap import; place them separately.", ctx.meshes));
    }
    if ctx.water_level.is_some() {
        not_exported.push("Water level: Studio heightmap import does not create water; use the Terrain Editor's Sea Level tool with the value below.".into());
    }
    if !s.colormap {
        not_exported.push("Materials: colormap export disabled; Studio will use its default material.".into());
    }
    let meta = Metadata {
        format: "astraeus-roblox-export",
        format_version: 2,
        generator: concat!("Astraeus Terrain Studio ", env!("CARGO_PKG_VERSION")),
        made_with: (!ctx.edition.is_pro()).then_some(astraeus_core::limits::FREE_METADATA_LINE),
        image: serde_json::json!({
            "heightmap": file(&paths.heightmap),
            "colormap": paths.colormap.as_ref().map(|p| file(p)),
            "width_px": img.width, "height_px": img.height,
            "heightmap_format": "PNG grayscale 16-bit",
            "colormap_format": "PNG RGB 8-bit, exact Roblox colour key, no anti-aliasing",
            "row_order": "row 0 = min Z (north, -Z) edge; rows advance toward +Z",
            "column_order": "column 0 = min X edge; columns advance toward +X",
            "resolution": s.resolution,
        }),
        terrain: serde_json::json!({
            "units": "studs",
            "studs_per_pixel": img.studs_per_pixel,
            "footprint_studs": [fw, fl],
            "origin_studs": o,
            "sample_convention": "cell-centre: pixel (c, r) covers [origin + c·spp, origin + (c+1)·spp) in X and the same for r in Z",
            "axes": ["+X = image right", "+Z = image down", "+Y = up (brighter = higher)"],
            "source_samples": [ctx.terrain.columns, ctx.terrain.rows],
            "source_spacing_studs": ctx.terrain.spacing,
        }),
        elevation: serde_json::json!({
            "min_height_studs": s.min_height, "max_height_studs": s.max_height,
            "world_min_y": o[1] + s.min_height, "world_max_y": o[1] + s.max_height,
            "encoding": "value = round(clamp((height - min) / (max - min), 0, 1) * 65535)",
        }),
        water: serde_json::json!({
            "water_level_studs": ctx.water_level,
            "world_water_y": ctx.water_level.map(|w| o[1] + w),
            "note": "metadata only; not encoded in the images",
        }),
        report: &report,
        not_exported,
        roblox: serde_json::json!({
            "import_region_size_studs": roblox_size,
            "import_region_center_studs": centre,
            "status": "Orientation, 4 studs/px, vertical scale and >8-bit precision verified in Studio (TEST-007, 2026-11-21). Absolute placement: Studio's heightmap importer placed the terrain about one voxel low in Y and Z (-3.6 / ~-4 studs, measured once, unverified); this is a property of that importer (schema 1.2 section 2.2), so request Position Y + 4 and Z + 4 to compensate.",
            "docs": "https://create.roblox.com/docs/building-and-visuals/studio-modeling/terrain",
        }),
    };
    let json = serde_json::to_vec_pretty(&meta).expect("metadata serialises");
    let instructions = import_instructions(&paths, img, s, &report, ctx, roblox_size, centre);
    let heightmap = encode_heightmap_png(img, s).map_err(ProjectError::Corrupt)?;
    save_bytes_atomically(&paths.heightmap, &heightmap, |_| Ok(()))?;
    if let Some(cp) = &paths.colormap {
        let colormap = encode_colormap_png(img).map_err(ProjectError::Corrupt)?;
        save_bytes_atomically(cp, &colormap, |_| Ok(()))?;
    }
    save_bytes_atomically(&paths.metadata, &json, |_| Ok(()))?;
    save_bytes_atomically(&paths.instructions, instructions.as_bytes(), |_| Ok(()))?;
    Ok(report)
}

#[allow(clippy::too_many_arguments)]
fn import_instructions(
    p: &ExportPaths,
    img: &ExportImage,
    s: &ExportSettings,
    r: &ExportReport,
    ctx: &ExportContext,
    size: [f32; 3],
    centre: [f32; 3],
) -> String {
    let f = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut t = String::new();
    t += "ASTRAEUS TERRAIN STUDIO - ROBLOX IMPORT INSTRUCTIONS\r\n\r\n";
    t += &format!("Heightmap: {} ({} x {} px, 16-bit grayscale)\r\n", f(&p.heightmap), img.width, img.height);
    match &p.colormap {
        Some(c) => t += &format!("Colormap:  {} (same size, Roblox colour key)\r\n", f(c)),
        None => t += "Colormap:  not exported\r\n",
    }
    t += &format!("Terrain:   {:.0} x {:.0} studs, heights {:.3} .. {:.3} studs\r\n", size[0], size[2], s.min_height, s.max_height);
    t += "\r\nEXACT VALUES TO TYPE INTO STUDIO\r\n";
    t += &format!("  Size      X = {:<12.2} Y = {:<12.2} Z = {:.2}   (studs)\r\n", size[0], size[1], size[2]);
    t += &format!("  Position  X = {:<12.2} Y = {:<12.2} Z = {:.2}\r\n", centre[0], centre[1], centre[2]);
    t += "  Size X and Z = image pixels x 4 (Studio always maps 1 pixel to 4 studs). Size Y = white - black.\r\n";
    t += "\r\nSTEPS IN ROBLOX STUDIO\r\n";
    t += "1. Open the Terrain Editor and go to the Create tab, then choose Import.\r\n";
    t += "2. Heightmap: select the heightmap file above.";
    t += if p.colormap.is_some() { " Colormap: select the colormap file.\r\n" } else { "\r\n" };
    t += "3. Turn OFF Snap to Voxels, so Studio keeps the exact values instead of rounding them to 4 studs.\r\n";
    t += "4. Type Size X, Y, Z and Position X, Y, Z exactly as listed above.\r\n";
    t += "5. Click Generate.\r\n\r\n";
    t += &format!(
        "Note (TEST-007, measured once, unverified): Studio's heightmap importer placed the terrain about one voxel low in Y and Z. To compensate, request Position {:.2}, {:.2}, {:.2} (Y + 4 and Z + 4). The WorldForger plugin writes voxels itself and is not affected.\r\n\r\n",
        centre[0],
        centre[1] + 4.0,
        centre[2] + 4.0
    );
    t += &format!("Black = {:.3} studs, white = {:.3} studs (relative to the datum at Y {:.3}).\r\n", s.min_height, s.max_height, img.origin[1]);
    t += &format!("Quantization: {:.6} studs per level. Clipped samples: {} below, {} above.\r\n", r.quantization_step, r.clipped_low, r.clipped_high);
    if img.studs_per_pixel != ROBLOX_STUDS_PER_PIXEL {
        t += &format!(
            "WARNING: this image uses {} studs per pixel, but Studio maps 1 pixel to 4 studs; the terrain will be scaled by {:.3}.\r\n",
            img.studs_per_pixel,
            ROBLOX_STUDS_PER_PIXEL / img.studs_per_pixel
        );
    }
    if r.exceeds_roblox_limit {
        t += "WARNING: the image exceeds Roblox's largest heightmap import (4096 x 4096 px = 16,384 x 16,384 studs). Use the Worldforger package for this terrain.\r\n";
    }
    if let Some(w) = ctx.water_level {
        t += &format!("\r\nWater: after import, use the Sea Level tool to fill water up to world Y {:.3}.\r\n", img.origin[1] + w);
    }
    t += "\r\nVerified in Studio (2026-11-21): image left = -X, image top = -Z, 1 px = 4 studs, height range = region Size Y.\r\n";
    t += "Not yet verified: absolute placement. A previous import sat about 3.6 studs lower and ~4 studs toward -Z than the requested region.\r\n";
    t += &format!(
        "\r\nNot included in this export: {} layer(s) and {} spline(s) are baked into the heights; {} mesh object(s) are not exported.\r\n",
        ctx.layers, ctx.splines, ctx.meshes
    );
    t
}

#[cfg(test)]
mod tests {
    use super::*;
    use astraeus_core::heightfield::{FIXTURE_CORNERS, asymmetric_fixture};

    fn fixture(spacing: f32) -> Heightfield {
        asymmetric_fixture(TerrainSpec::from_footprint(256.0, 192.0, spacing).unwrap()).unwrap()
    }

    #[test]
    fn encoding_endpoints_and_clipping() {
        let s = ExportSettings { min_height: 0.0, max_height: 100.0, resolution: Resolution::Native, colormap: false };
        assert_eq!(encode_value(0.0, &s), 0);
        assert_eq!(encode_value(100.0, &s), 65535);
        assert_eq!(encode_value(-5.0, &s), 0);
        assert_eq!(encode_value(50.0, &s), 32768);
        assert!(ExportSettings { min_height: 5.0, max_height: 5.0, ..s }.validate().is_err());
    }

    #[test]
    fn four_stud_resampling_keeps_footprint_and_corners() {
        let f = fixture(2.0);
        let mats = vec![Material::Rock.index(); f.spec().sample_count()];
        let s = ExportSettings { min_height: 0.0, max_height: 200.0, resolution: Resolution::RobloxFourStuds, colormap: true };
        let img = prepare(&f, &mats, &s).unwrap();
        assert_eq!((img.width, img.height), (64, 48));
        assert!(img.heights[0] < 15.0 && img.heights[63] > 30.0 && img.heights[63] < 45.0, "corner orientation preserved");
        let native = prepare(&fixture(4.0), &vec![0; 64 * 48], &ExportSettings { resolution: Resolution::Native, ..s }).unwrap();
        assert_eq!(native.heights[0], FIXTURE_CORNERS[0]);
        let r = analyze(&img, &s).unwrap();
        assert_eq!(r.materials, vec![("Rock".to_string(), 64 * 48)]);
    }

    #[test]
    fn writes_all_files() {
        let dir = std::env::temp_dir().join(format!("astraeus-export-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = fixture(4.0);
        let mut mats = vec![Material::Grass.index(); f.spec().sample_count()];
        mats[0] = Material::Snow.index();
        let s = ExportSettings::from_data(&f);
        let img = prepare(&f, &mats, &s).unwrap();
        let free = astraeus_core::Edition::Free;
        let mut ctx = ExportContext { terrain: *f.spec(), water_level: Some(20.0), layers: 1, splines: 0, meshes: 0, edition: astraeus_core::Edition::Pro };
        let p = dir.join("t.png");
        write_export(&p, &img, &s, &ctx).ok().unwrap();
        let paths = export_paths(&p, true);
        let line = astraeus_core::limits::FREE_METADATA_LINE;
        assert!(!std::fs::read_to_string(&paths.metadata).unwrap().contains(line), "Pro metadata has no Free line");
        let png_pro = std::fs::read(&paths.heightmap).unwrap();
        ctx.edition = free;
        write_export(&p, &img, &s, &ctx).ok().unwrap();
        assert!(std::fs::read_to_string(&paths.metadata).unwrap().contains(line), "Free metadata says so");
        assert_eq!(std::fs::read(&paths.heightmap).unwrap(), png_pro, "terrain data is not watermarked");
        // Over the Free limits (a project opened from Pro): refused, nothing replaced.
        for (cols, layers, splines) in [(513, 1, 0), (64, 4, 0), (64, 1, 2)] {
            let big = ExportContext { terrain: TerrainSpec { columns: cols, ..*f.spec() }, layers, splines, ..ctx };
            assert!(matches!(write_export(&dir.join("big.png"), &img, &s, &big), Err(ProjectError::Locked(_))));
            assert!(!dir.join("big.png").exists());
        }
        for q in [&paths.heightmap, paths.colormap.as_ref().unwrap(), &paths.metadata, &paths.instructions] {
            assert!(q.exists(), "{}", q.display());
        }
        let cm = std::fs::read(paths.colormap.unwrap()).unwrap();
        let dec = png::Decoder::new(std::io::Cursor::new(cm));
        let mut rd = dec.read_info().unwrap();
        let mut buf = vec![0; rd.output_buffer_size().unwrap()];
        rd.next_frame(&mut buf).unwrap();
        assert_eq!(&buf[0..3], &Material::Snow.colormap_rgb());
        assert_eq!(&buf[3..6], &Material::Grass.colormap_rgb());
        let txt = std::fs::read_to_string(paths.instructions).unwrap();
        assert!(txt.contains("Sea Level") && txt.contains("Position"));
        assert!(txt.contains("TEST-007") && txt.contains("unverified"), "importer shift note (schema 2.2)");
    }
}
