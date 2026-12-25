#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod anim;
mod app;
mod art;
mod config;
mod db;
#[cfg(windows)]
mod drag_drop;
#[cfg(windows)]
mod drag_out;
mod drive_release;
mod duplicates;
#[cfg(windows)]
mod eject;
#[cfg(windows)]
mod file_engine;
mod flourish;
mod folder_cover;
mod folder_view;
mod font_preview;
mod foldersize;
mod guide;
mod guide_text;
mod model3d;
mod models;
mod open_with;
mod scanner;
mod shared_file;
#[cfg(windows)]
mod shell_menu;
mod theme;
mod thumbs;
mod ui_icons;
mod util;
mod video;
mod win_fs;
mod window_memory;
mod window_place;

use app::HanapApp;

fn main() -> eframe::Result<()> {
    // Keep Hanap responsive when another program (e.g. a 6-core Phloem job) saturates the CPU.
    #[cfg(windows)]
    unsafe {
        use windows::Win32::System::Threading::{
            GetCurrentProcess, SetPriorityClass, ABOVE_NORMAL_PRIORITY_CLASS,
        };
        if let Err(e) = SetPriorityClass(GetCurrentProcess(), ABOVE_NORMAL_PRIORITY_CLASS) {
            eprintln!("Hanap: could not raise its own priority: {e}");
        }
    }
    // [Claude] 1.0.14: the window's thread above Hanap's own workers, which lower themselves
    // (util::lower_this_thread).
    util::raise_ui_thread();

    // Optional folder/drive argument passed from Windows Explorer's "Open in Hanap" right-click menu.
    // "--select <file>" (used by Duplicates' Show in Hanap) opens a new window at the file's
    // folder with that file selected.
    let args: Vec<String> = std::env::args().collect();
    let mut select_file: Option<String> = None;
    // [Claude] 1.0.17: "--tabs <front> <tab>..." reopens one window of the last session
    // (started by the first window, see window_memory.rs).
    let mut restore: Option<(Vec<String>, usize)> = None;
    let initial_folder = if args.get(1).is_some_and(|a| a == "--tabs") {
        let front = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(0);
        restore = Some((args.iter().skip(3).cloned().collect(), front));
        None
    } else if args.get(1).map(|a| a == "--select").unwrap_or(false) {
        select_file = args
            .get(2)
            .map(|s| s.trim().trim_matches('"').to_string())
            .filter(|s| !s.is_empty());
        select_file.as_ref().and_then(|f| {
            std::path::Path::new(f)
                .parent()
                .map(|p| p.to_string_lossy().to_string())
                .filter(|p| !p.is_empty())
        })
    } else {
        args.get(1)
            .map(|s| s.trim().trim_matches('"').to_string())
            .filter(|s| !s.is_empty())
    };

    // Pass Windows shell CLSID / special folders (e.g. Control Panel, Recycle Bin) straight to Explorer
    if let Some(ref arg) = initial_folder {
        let lower = arg.to_ascii_lowercase();
        if arg.starts_with("::") || lower.starts_with("shell:") {
            let _ = std::process::Command::new("explorer.exe").arg(arg).spawn();
            return Ok(());
        }
    }

    // Title bar and taskbar icon. The .exe's own icon is added by build.rs.
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/app_icon.png"))
        .expect("assets/app_icon.png is built into the program");

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_icon(icon)
            .with_title(concat!("Hanap ", env!("CARGO_PKG_VERSION")))
            // The first time only; after that window_place.rs brings back the last size.
            .with_inner_size([1120.0, 680.0])
            .with_min_inner_size([460.0, 320.0]),
        ..Default::default()
    };

    let result = eframe::run_native(
        "Hanap",
        options,
        Box::new(move |cc| Ok(Box::new(HanapApp::new(cc, initial_folder, select_file, restore)))),
    );
    file_engine::wait_until_done();
    result
}
