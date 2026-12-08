#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod anim;
mod app;
mod art;
mod config;
mod db;
mod duplicates;
mod flourish;
mod guide;
mod guide_text;
mod models;
mod scanner;
mod theme;
mod thumbs;
mod ui_icons;
mod util;
mod video;
mod win_fs;

use app::HanapApp;

fn main() -> eframe::Result<()> {
    // Optional folder/drive argument passed from Windows Explorer's "Open in Hanap" right-click menu.
    let initial_folder = std::env::args()
        .nth(1)
        .map(|s| s.trim().trim_matches('"').to_string())
        .filter(|s| !s.is_empty());

    // Pass Windows shell CLSID / special folders (e.g. Control Panel, Recycle Bin) straight to Explorer
    if let Some(ref arg) = initial_folder {
        let lower = arg.to_ascii_lowercase();
        if arg.starts_with("::") || lower.starts_with("shell:") {
            let _ = std::process::Command::new("explorer.exe").arg(arg).spawn();
            return Ok(());
        }
    }

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Hanap")
            .with_inner_size([1380.0, 860.0])
            .with_min_inner_size([960.0, 600.0]),
        ..Default::default()
    };

    eframe::run_native(
        "Hanap",
        options,
        Box::new(move |cc| Ok(Box::new(HanapApp::new(cc, initial_folder)))),
    )
}
