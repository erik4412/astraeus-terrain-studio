#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Astraeus Terrain Studio — native Windows terrain editor for Roblox.

mod app;
mod dialogs;
mod interaction;
mod import_ui;
mod jobs;
mod panels;
mod script;
mod settings;
mod objects_ui;
mod spline_ui;
mod water_ui;
// [wave2:B] begin
mod vegetation_ui;
// [wave2:B] end
mod stats;
mod theme;
mod tools;
mod viewport;

use eframe::egui;

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().collect();
    // --self-test <dir> [--samples N]: scripted end-to-end demonstration in the real window.
    let script = args.iter().position(|a| a == "--self-test").map(|i| {
        let dir = args.get(i + 1).cloned().unwrap_or_else(|| "astraeus-self-test".into());
        let samples = args.iter().position(|a| a == "--samples").and_then(|j| args.get(j + 1)).and_then(|s| s.parse().ok()).unwrap_or(512);
        script::Script::new(dir.into(), samples)
    });
    let open = args.iter().skip(1).find(|a| a.to_ascii_lowercase().ends_with(".astraeus")).map(std::path::PathBuf::from);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Astraeus Terrain Studio")
            .with_app_id("astraeus-terrain-studio")
            .with_inner_size([1600.0, 960.0])
            .with_min_inner_size([960.0, 600.0])
            // The self-test must never take keyboard focus from whatever the user is doing.
            .with_active(script.is_none()),
        renderer: eframe::Renderer::Wgpu,
        // The self-test must not read or write the user's saved layout.
        persist_window: script.is_none(),
        ..Default::default()
    };
    let app_name = if script.is_some() { "Astraeus Terrain Studio (self-test)" } else { "Astraeus Terrain Studio" };
    eframe::run_native(app_name, options, Box::new(move |cc| Ok(Box::new(app::EditorApp::new(cc, script, open)))))
}
