//! `--snapshot <dir>`: saves the app's own frame (never the screen) for the welcome view and every
//! workflow tab as PNGs, then closes. For checking the interface without touching the user's desktop.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use eframe::egui;

use crate::app::{Command, EditorApp};
use crate::tools::Workspace;

pub struct Snapshot {
    dir: PathBuf,
    shot: usize,
    frame: u32,
    requested: bool,
    slot: Arc<Mutex<Option<Arc<egui::ColorImage>>>>,
    /// `--product-shots`: one scene per picture, cropped to the 3D view.
    product: bool,
}

impl Snapshot {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir, shot: 0, frame: 0, requested: false, slot: Arc::default(), product: false }
    }

    pub fn product(dir: PathBuf) -> Self {
        Self { product: true, ..Self::new(dir) }
    }

    /// Call once per frame after the UI is built. Returns false when every shot is saved.
    pub fn tick(&mut self, app: &mut EditorApp, ctx: &egui::Context) -> bool {
        if self.product {
            return self.tick_product(app, ctx);
        }
        let names: Vec<String> = std::iter::once("0-welcome".to_owned())
            .chain(Workspace::ALL.iter().enumerate().map(|(k, w)| format!("{}-{}", k + 1, w.label().to_lowercase())))
            .collect();
        // Presentation for the shots, in memory only (the project file is never saved): material shading,
        // a meadow, and the camera a bit closer.
        if self.shot == 0 && self.frame == 20 {
            use astraeus_core::vegetation::presets::{Scene, scene};
            app.view.color_mode = astraeus_render::ColorMode::Material;
            app.edit("Snapshot plants", |d| d.vegetation.extend(scene(Scene::Meadow, 0x5EED).0));
            app.frame_terrain();
            app.camera.distance *= 0.62;
        }
        let image = self.slot.lock().ok().and_then(|mut s| s.take());
        if let Some(img) = image {
            let path = self.dir.join(format!("{}.png", names[self.shot]));
            if let Err(e) = save_png(&path, &img) {
                eprintln!("snapshot {}: {e}", path.display());
            }
            self.shot += 1;
            self.frame = 0;
            self.requested = false;
            if self.shot >= names.len() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                return false;
            }
            app.request(Command::Workspace(Workspace::ALL[self.shot - 1]));
        }
        self.frame += 1;
        // Let layout, area sizes and the 3D view settle before capturing.
        if self.frame > 40 && !self.requested {
            let slot = self.slot.clone();
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |img| {
                if let Ok(mut s) = slot.lock() {
                    *s = Some(img);
                }
            })));
            self.requested = true;
        }
        ctx.request_repaint();
        true
    }

    fn tick_product(&mut self, app: &mut EditorApp, ctx: &egui::Context) -> bool {
        let shots = crate::product_shots::shots();
        if self.shot >= shots.len() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return false;
        }
        let shot = &shots[self.shot];
        if self.frame == 0 {
            app.replace_document((shot.build)(), None, 0);
            app.welcome = false;
            app.clean_view = !shot.ui;
            app.view.color_mode = astraeus_render::ColorMode::Material;
            app.view.grid = false;
            app.view.water = true;
            app.view.contour_interval = 0.0;
            (app.view.sun_azimuth, app.view.sun_elevation) = shot.sun;
        }
        // A new document is framed on the next view frame, so set the camera after that has happened.
        if self.frame == 10 {
            app.frame_terrain();
            app.camera.yaw = shot.yaw;
            app.camera.pitch = shot.pitch;
            app.camera.distance *= shot.distance;
        }
        let image = self.slot.lock().ok().and_then(|mut s| s.take());
        if let Some(img) = image {
            let path = self.dir.join(format!("{}.png", shot.name));
            if let Err(e) = save_png(&path, &img) {
                eprintln!("product shot {}: {e}", path.display());
            }
            self.shot += 1;
            self.frame = 0;
            self.requested = false;
            ctx.request_repaint();
            return true;
        }
        self.frame += 1;
        // Give the new terrain time to mesh, plants to scatter and the layout to settle before capturing.
        if self.frame > 900 && !self.requested {
            let slot = self.slot.clone();
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |img| {
                if let Ok(mut s) = slot.lock() {
                    *s = Some(img);
                }
            })));
            self.requested = true;
        }
        ctx.request_repaint();
        true
    }
}

/// The landscape `--snapshot` shows when no project is given: noise mountains shaped by hydraulic and thermal
/// erosion, grass/rock/snow rules and a lake level. Built with the real operations, as editable layers.
pub fn showcase() -> astraeus_core::Document {
    use astraeus_core::erosion::{HydraulicParams, ThermalParams};
    use astraeus_core::noise::NoiseParams;
    use astraeus_core::ops::{OpInput, OperationSpec, Scope};
    use astraeus_core::{Document, Edition, Heightfield, Material, MaterialRule, TerrainSpec, TiledRaster};
    use std::sync::atomic::{AtomicBool, AtomicU32};

    let spec = TerrainSpec::from_footprint(2048.0, 2048.0, 4.0).expect("valid");
    let mut doc = Document::from_base(&Heightfield::flat(spec, 0.0).expect("valid"));
    let ops = [
        OperationSpec::Noise { params: NoiseParams { seed: 11, feature_size: 1000.0, amplitude: 360.0, octaves: 7, persistence: 0.48, ..Default::default() }, scope: Scope::WholeTerrain },
        OperationSpec::Hydraulic { params: HydraulicParams { seed: 5, droplets: 400_000, ..Default::default() }, scope: Scope::WholeTerrain },
        OperationSpec::Thermal { params: ThermalParams { iterations: 30, talus_deg: 38.0, strength: 0.4 }, scope: Scope::WholeTerrain },
    ];
    for op in ops {
        let input = OpInput::capture(&doc, &doc.composite(), Scope::WholeTerrain);
        let Ok(delta) = astraeus_core::ops::run(Edition::Pro, &op, &input, &AtomicU32::new(0), &AtomicBool::new(false)) else { continue };
        let top = doc.layers.last().map(|l| l.id);
        if let Ok(id) = doc.add_user_layer(Edition::Pro, &op.layer_name(), op.source(), top)
            && let Some(l) = doc.layer_mut(id)
        {
            l.delta = TiledRaster::from_slice(spec.columns, spec.rows, &delta);
        }
    }
    let comp = doc.composite();
    let (lo, hi) = comp.heights().iter().fold((f32::MAX, f32::MIN), |(a, b), &h| (a.min(h), b.max(h)));
    let water = lo + (hi - lo) * 0.22;
    doc.water_level = Some(water);
    doc.default_material = Material::Grass;
    doc.material_rules = vec![
        MaterialRule { min_slope_deg: 40.0, ..MaterialRule::new(Material::Rock) },
        MaterialRule { min_elevation: lo + (hi - lo) * 0.84, max_slope_deg: 42.0, ..MaterialRule::new(Material::Snow) },
        MaterialRule { min_slope_deg: 29.0, ..MaterialRule::new(Material::Ground) },
    ];
    doc
}

fn save_png(path: &std::path::Path, img: &egui::ColorImage) -> Result<(), Box<dyn std::error::Error>> {
    std::fs::create_dir_all(path.parent().unwrap_or(std::path::Path::new(".")))?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(std::fs::File::create(path)?), img.size[0] as u32, img.size[1] as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let bytes: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
    enc.write_header()?.write_image_data(&bytes)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn showcase_is_a_finite_landscape_with_lakes() {
        let doc = super::showcase();
        let h = doc.composite();
        let (lo, hi) = h.heights().iter().fold((f32::MAX, f32::MIN), |(a, b), &v| (a.min(v), b.max(v)));
        eprintln!("showcase: {} layers, heights {lo} .. {hi}, water {:?}", doc.layers.len(), doc.water_level);
        assert!(h.heights().iter().all(|v| v.is_finite()));
        assert!(hi - lo > 80.0 && hi - lo < 2000.0, "{lo} .. {hi}");
        assert!(doc.water_level.is_some_and(|w| w > lo && w < hi));
    }
}
