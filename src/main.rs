#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod config;
mod db;
mod duplicates;
mod flourish;
mod models;
mod scanner;
mod util;
mod video;

use app::HanapApp;

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Hanap — Fast File & Video Search")
            .with_inner_size([1360.0, 840.0])
            .with_min_inner_size([960.0, 600.0]),
        ..Default::default()
    };

    eframe::run_native(
        "Hanap",
        options,
        Box::new(|cc| Ok(Box::new(HanapApp::new(cc)))),
    )
}
