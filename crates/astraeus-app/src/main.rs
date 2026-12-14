#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Astraeus Terrain Studio — native Windows terrain editor for Roblox.

mod app;
mod capture;
mod dialogs;
mod help;
mod interaction;
mod import_ui;
mod jobs;
mod panels;
mod script;
mod settings;
mod product_shots;
mod snapshot;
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

const NAME: &str = if cfg!(feature = "pro") { "Astraeus Terrain Studio Pro" } else { "Astraeus Terrain Studio" };

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().collect();
    // --dump-roblox <dir>: write the product-shot terrains for Roblox Studio, then quit (no window).
    if let Some(i) = args.iter().position(|a| a == "--dump-roblox") {
        let dir = std::path::PathBuf::from(args.get(i + 1).cloned().unwrap_or_else(|| "roblox-dump".into()));
        if let Err(e) = product_shots::dump(&dir) {
            eprintln!("dump-roblox: {e}");
        }
        return Ok(());
    }
    // --self-test <dir> [--samples N]: scripted end-to-end demonstration in the real window.
    let script = args.iter().position(|a| a == "--self-test").map(|i| {
        let dir = args.get(i + 1).cloned().unwrap_or_else(|| "astraeus-self-test".into());
        let samples = args.iter().position(|a| a == "--samples").and_then(|j| args.get(j + 1)).and_then(|s| s.parse().ok()).unwrap_or(512);
        script::Script::new(dir.into(), samples)
    });
    // --snapshot <dir> [project.astraeus]: save the app's own frame for the welcome view and each tab, then quit.
    // Without a project it shows the built-in showcase landscape.
    let snapshot = args.iter().position(|a| a == "--snapshot" || a == "--product-shots").map(|i| {
        let dir = args.get(i + 1).cloned().unwrap_or_else(|| "astraeus-snapshot".into()).into();
        if args[i] == "--product-shots" { snapshot::Snapshot::product(dir) } else { snapshot::Snapshot::new(dir) }
    });
    let headless = script.is_some() || snapshot.is_some();
    let open = args.iter().skip(1).find(|a| a.to_ascii_lowercase().ends_with(".astraeus")).map(std::path::PathBuf::from);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(NAME)
            .with_app_id("astraeus-terrain-studio")
            .with_inner_size(if args.iter().any(|a| a == "--product-shots") { [1920.0, 1080.0] } else { [1600.0, 960.0] })
            .with_min_inner_size([960.0, 600.0])
            // The self-test must never take keyboard focus from whatever the user is doing.
            .with_active(!headless),
        renderer: eframe::Renderer::Wgpu,
        // The self-test must not read or write the user's saved layout.
        persist_window: !headless,
        ..Default::default()
    };
    let app_name = if script.is_some() { "Astraeus Terrain Studio (self-test)" } else { NAME };
    eframe::run_native(
        app_name,
        options,
        Box::new(move |cc| {
            let showcase = snapshot.is_some() && open.is_none();
            let mut app = app::EditorApp::new(cc, script, open);
            if showcase {
                // No project given: snapshot the built-in showcase landscape (version only matters for opened files).
                app.replace_document(snapshot::showcase(), None, 0);
            }
            if snapshot.is_some() {
                // Shots show the interface, not the user's recovery prompt (checkpoints stay on disk).
                app.dialogs.recovery = None;
            }
            app.snapshot = snapshot;
            Ok(Box::new(app))
        }),
    )
}
