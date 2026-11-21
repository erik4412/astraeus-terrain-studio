#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Astraeus Terrain Studio — native Windows terrain sculpting for Roblox.

mod app;
mod interaction;
mod script;
mod stats;
mod theme;

use eframe::egui;

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().collect();
    // --self-test <dir> [--samples N]: scripted acceptance run in the real window.
    let script = args.iter().position(|a| a == "--self-test").map(|i| {
        let dir = args.get(i + 1).cloned().unwrap_or_else(|| "astraeus-self-test".into());
        let samples = args
            .iter()
            .position(|a| a == "--samples")
            .and_then(|j| args.get(j + 1))
            .and_then(|s| s.parse().ok())
            .unwrap_or(256);
        script::Script::new(dir.into(), samples)
    });
    let open = args.iter().skip(1).find(|a| a.to_ascii_lowercase().ends_with(".astraeus")).map(std::path::PathBuf::from);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Astraeus Terrain Studio")
            .with_inner_size([1440.0, 900.0])
            .with_min_inner_size([900.0, 560.0]),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    eframe::run_native("Astraeus Terrain Studio", options, Box::new(move |cc| Ok(Box::new(app::EditorApp::new(cc, script, open)))))
}
