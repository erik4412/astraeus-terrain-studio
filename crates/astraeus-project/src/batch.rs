//! Batch export (F123, Pro): one run writes the Roblox heightmap + colormap and an Astraeus Link package for each of
//! several project files. A project that fails (unreadable, over the edition's limits) is reported and the run goes
//! on with the next one; existing files with the same names in the output folder are replaced.

use std::path::{Path, PathBuf};

use astraeus_core::Edition;

use crate::export::{ExportContext, ExportSettings};

/// Exports one project into `out_dir` as `<stem>.png` (+ colormap and metadata) and `<stem>.astlink`.
pub fn export_one(project: &Path, out_dir: &Path, ed: Edition) -> Result<String, String> {
    let (doc, _) = crate::project::load_document(project).map_err(|e| e.to_string())?;
    ed.check_document(&doc).map_err(|l| l.to_string())?;
    let stem = project.file_stem().map_or("terrain".into(), |s| s.to_string_lossy().into_owned());
    let comp = doc.composite();
    let mut mats = Vec::new();
    doc.resolve_materials(&comp, doc.spec.full_rect(), &mut mats);
    let settings = ExportSettings::from_data(&comp);
    let info = ExportContext { terrain: doc.spec, water_level: doc.water_level, layers: doc.layers.len(), splines: doc.splines.len(), meshes: doc.meshes.len(), edition: ed };
    let img = crate::export::prepare(&comp, &mats, &settings)?;
    crate::export::write_export(&out_dir.join(format!("{stem}.png")), &img, &settings, &info).map_err(|e| e.to_string())?;
    let plan = crate::wfg::link_plan(&doc, &stem, &comp, &mats);
    let bytes = crate::wfg::write_link(&out_dir.join(format!("{stem}.astlink")), &plan, ed).map_err(|e| e.to_string())?;
    Ok(format!("{stem}: heightmap, colormap and Link package ({:.1} MB)", bytes as f64 / 1e6))
}

/// Exports every project; one result per project, in order.
pub fn batch_export(projects: &[PathBuf], out_dir: &Path, ed: Edition) -> Vec<(PathBuf, Result<String, String>)> {
    projects.iter().map(|p| (p.clone(), export_one(p, out_dir, ed))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use astraeus_core::{Document, Heightfield, TerrainSpec};

    #[test]
    fn batch_export_writes_each_project_and_reports_failures() {
        let dir = std::env::temp_dir().join(format!("astraeus-batch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let s = TerrainSpec::from_footprint(64.0, 32.0, 4.0).unwrap();
        let mut paths = Vec::new();
        for (k, name) in ["alpha", "beta"].iter().enumerate() {
            let h = Heightfield::from_raw(s, (0..128).map(|i| (i % 16) as f32 + k as f32).collect()).unwrap();
            let p = dir.join(format!("{name}.astraeus"));
            crate::project::save_document(&p, &Document::from_base(&h)).unwrap();
            paths.push(p);
        }
        paths.push(dir.join("missing.astraeus"));
        let out = dir.join("out");
        std::fs::create_dir_all(&out).unwrap();
        let r = batch_export(&paths, &out, Edition::Pro);
        assert!(r[0].1.is_ok() && r[1].1.is_ok() && r[2].1.is_err(), "{r:?}");
        for f in ["alpha.png", "alpha.astlink", "beta.png", "beta.astlink"] {
            assert!(out.join(f).exists(), "{f}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
