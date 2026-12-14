//! Export for other engines (F129, Pro): Unity (16-bit little-endian RAW), Unreal and Godot (16-bit grayscale PNG)
//! and OBJ (the terrain as a mesh in studs). Each heightmap export writes a `<name>_info.txt` next to it with the
//! size and height range to enter in the engine, since none of these formats store scale.

use std::path::Path;

use astraeus_core::Heightfield;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Engine {
    Unity,
    Unreal,
    Godot,
    Obj,
}

impl Engine {
    pub const ALL: [Engine; 4] = [Engine::Unity, Engine::Unreal, Engine::Godot, Engine::Obj];
    pub fn label(self) -> &'static str {
        match self {
            Engine::Unity => "Unity",
            Engine::Unreal => "Unreal Engine",
            Engine::Godot => "Godot",
            Engine::Obj => "OBJ mesh",
        }
    }
    pub fn extension(self) -> &'static str {
        match self {
            Engine::Unity => "raw",
            Engine::Unreal | Engine::Godot => "png",
            Engine::Obj => "obj",
        }
    }
}

/// Heights scaled to 0..=65535 over [lo, hi] (row 0 = min Z, as everywhere in this app).
fn quantise(f: &Heightfield) -> (Vec<u16>, f32, f32) {
    let (lo, hi) = f.min_max();
    let span = (hi - lo).max(1e-3);
    (f.heights().iter().map(|h| (((h - lo) / span) * 65535.0).round().clamp(0.0, 65535.0) as u16).collect(), lo, hi)
}

fn info_text(e: Engine, f: &Heightfield, lo: f32, hi: f32) -> String {
    let s = f.spec();
    let (w, l) = s.footprint();
    let m = |studs: f32| studs * 0.28;
    let how = match e {
        Engine::Unity => format!(
            "Unity: Terrain › Terrain Settings › Import Raw…: Depth 16 bit, Byte order Windows (little-endian), Width {c}, Height {r}, Flip vertically off.\nTerrain size: width {w:.0}, length {l:.0}, height {h:.1} (studs; × 0.28 for metres: {mw:.1} × {ml:.1} × {mh:.1} m).\nUnity terrains need (2^n + 1) samples per side (e.g. 513, 1025, 2049); resample first if yours differ.",
            c = s.columns, r = s.rows, h = hi - lo, mw = m(w), ml = m(l), mh = m(hi - lo)
        ),
        Engine::Unreal => format!(
            "Unreal Engine: Landscape mode › Import from File: this 16-bit PNG ({c} × {r}).\nScale: X/Y = {sx:.2} cm per sample, Z = {sz:.4} (so 0..65535 spans {mh:.1} m); 1 stud ≈ 28 cm.\nUnreal prefers sizes such as 1009 or 2017 per side.",
            c = s.columns, r = s.rows, sx = s.spacing * 28.0, sz = m(hi - lo) * 100.0 / 512.0, mh = m(hi - lo)
        ),
        Engine::Godot => format!(
            "Godot (Terrain3D or HTerrain): import this 16-bit PNG ({c} × {r}) as the heightmap.\nHeight range {h:.1} studs ({mh:.1} m); one sample every {sp} studs ({msp:.2} m).",
            c = s.columns, r = s.rows, h = hi - lo, mh = m(hi - lo), sp = s.spacing, msp = m(s.spacing)
        ),
        Engine::Obj => String::new(),
    };
    format!("Exported by Astraeus Terrain Studio.\nFootprint {w:.0} × {l:.0} studs, elevation {lo:.2} to {hi:.2} studs relative to the datum.\n{how}\n")
}

/// Writes `heights` for `engine` at `path`. OBJ uses every `obj_step`-th sample (1 = full resolution).
pub fn export_engine(engine: Engine, f: &Heightfield, path: &Path, obj_step: u32) -> Result<String, String> {
    let s = f.spec();
    let io = |e: std::io::Error| e.to_string();
    match engine {
        Engine::Unity => {
            let (q, lo, hi) = quantise(f);
            let bytes: Vec<u8> = q.iter().flat_map(|v| v.to_le_bytes()).collect();
            std::fs::write(path, bytes).map_err(io)?;
            std::fs::write(path.with_file_name(info_name(path)), info_text(engine, f, lo, hi)).map_err(io)?;
        }
        Engine::Unreal | Engine::Godot => {
            let (q, lo, hi) = quantise(f);
            let mut out = Vec::new();
            {
                let mut enc = png::Encoder::new(&mut out, s.columns, s.rows);
                enc.set_color(png::ColorType::Grayscale);
                enc.set_depth(png::BitDepth::Sixteen);
                let data: Vec<u8> = q.iter().flat_map(|v| v.to_be_bytes()).collect();
                enc.write_header().map_err(|e| e.to_string())?.write_image_data(&data).map_err(|e| e.to_string())?;
            }
            std::fs::write(path, out).map_err(io)?;
            std::fs::write(path.with_file_name(info_name(path)), info_text(engine, f, lo, hi)).map_err(io)?;
        }
        Engine::Obj => {
            use std::io::Write;
            let step = obj_step.max(1);
            let cols: Vec<u32> = (0..s.columns).step_by(step as usize).chain((s.columns > 1 && !(s.columns - 1).is_multiple_of(step)).then_some(s.columns - 1)).collect();
            let rows: Vec<u32> = (0..s.rows).step_by(step as usize).chain((s.rows > 1 && !(s.rows - 1).is_multiple_of(step)).then_some(s.rows - 1)).collect();
            let mut w = std::io::BufWriter::new(std::fs::File::create(path).map_err(io)?);
            writeln!(w, "# Astraeus Terrain Studio terrain, units = studs, +Y up\no terrain").map_err(io)?;
            for &j in &rows {
                for &i in &cols {
                    let (x, z) = s.sample_xz(i, j);
                    writeln!(w, "v {x} {} {z}", f.get(i, j) + s.origin[1]).map_err(io)?;
                }
            }
            let nc = cols.len();
            for jj in 0..rows.len() - 1 {
                for ii in 0..nc - 1 {
                    let (a, b, c, d) = (jj * nc + ii + 1, jj * nc + ii + 2, (jj + 1) * nc + ii + 1, (jj + 1) * nc + ii + 2);
                    // Counter-clockwise seen from above (+Y), so normals point up.
                    writeln!(w, "f {a} {c} {b}\nf {b} {c} {d}").map_err(io)?;
                }
            }
            w.flush().map_err(io)?;
            return Ok(format!("{} vertices, {} triangles", nc * rows.len(), 2 * (nc - 1) * (rows.len() - 1)));
        }
    }
    Ok(format!("{} × {} samples", s.columns, s.rows))
}

fn info_name(path: &Path) -> String {
    format!("{}_info.txt", path.file_stem().map_or("terrain".into(), |s| s.to_string_lossy().into_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use astraeus_core::TerrainSpec;

    #[test]
    fn engine_exports_write_their_formats() {
        let dir = std::env::temp_dir().join(format!("astraeus-engines-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let s = TerrainSpec::from_footprint(16.0, 12.0, 4.0).unwrap(); // 4 × 3
        let f = Heightfield::from_raw(s, (0..12).map(|k| k as f32).collect()).unwrap();
        export_engine(Engine::Unity, &f, &dir.join("t.raw"), 1).unwrap();
        let raw = std::fs::read(dir.join("t.raw")).unwrap();
        assert_eq!((raw.len(), &raw[0..2], &raw[22..24]), (24, &[0u8, 0][..], &[255u8, 255][..]), "LE u16, 0 → lowest, 65535 → highest");
        assert!(std::fs::read_to_string(dir.join("t_info.txt")).unwrap().contains("Width 4, Height 3"));
        export_engine(Engine::Unreal, &f, &dir.join("t.png"), 1).unwrap();
        let r = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(dir.join("t.png")).unwrap())).read_info().unwrap();
        assert_eq!((r.info().width, r.info().height, r.info().bit_depth), (4, 3, png::BitDepth::Sixteen));
        let msg = export_engine(Engine::Obj, &f, &dir.join("t.obj"), 2).unwrap();
        let obj = std::fs::read_to_string(dir.join("t.obj")).unwrap();
        assert_eq!((obj.lines().filter(|l| l.starts_with("v ")).count(), obj.lines().filter(|l| l.starts_with("f ")).count()), (6, 4), "{msg}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
