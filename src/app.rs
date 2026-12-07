use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crossbeam_channel::{Receiver, Sender};
use egui::{Color32, Context, RichText, TextureHandle, Vec2};
use notify::RecommendedWatcher;

use crate::config::AppConfig;
use crate::db::Database;
use crate::duplicates::{load_duplicate_groups, run_duplicate_scan_in_background};
use crate::flourish::SeasonalFlourish;
use crate::models::{
    BgEvent, DriveConfig, DriveStats, DuplicateGroup, FileCategory, FileRecord, FlourishMode,
    SearchQuery, SortField, SqlQueryResult, ViewMode,
};
use crate::scanner::{scan_drive_in_background, start_live_watcher};
use crate::util::{
    extract_drive_label, format_bytes, format_duration, format_resolution, format_timestamp,
    move_to_recycle_bin, open_file, reveal_in_folder,
};
use crate::video::{
    check_ffmpeg_available, load_preview_color_image, probe_pending_videos_in_background,
    probe_single_video_in_background,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveTab {
    Search,
    Duplicates,
    SqlPlayground,
    DrivesAndSettings,
}

struct StarterQuery {
    title: &'static str,
    description: &'static str,
    sql: &'static str,
}

const STARTER_QUERIES: &[StarterQuery] = &[
    StarterQuery {
        title: "Longest Videos",
        description: "Top 25 longest videos across all drives",
        sql: "SELECT\n    f.name,\n    f.drive,\n    ROUND(v.duration_sec / 60.0, 1) AS minutes,\n    v.width || 'x' || v.height AS resolution,\n    ROUND(f.size_bytes / 1048576.0, 1) AS size_mb,\n    f.parent_dir\nFROM files f\nJOIN videos v ON v.file_id = f.id\nWHERE v.duration_sec IS NOT NULL\nORDER BY v.duration_sec DESC\nLIMIT 25;",
    },
    StarterQuery {
        title: "Storage Per Drive",
        description: "Total files and GB used on each drive",
        sql: "SELECT\n    drive,\n    COUNT(*) AS total_files,\n    ROUND(SUM(size_bytes) / 1073741824.0, 2) AS total_gb\nFROM files\nWHERE is_dir = 0\nGROUP BY drive\nORDER BY total_gb DESC;",
    },
    StarterQuery {
        title: "Files by Category",
        description: "Videos vs Images vs Audio vs Docs",
        sql: "SELECT\n    category,\n    COUNT(*) AS file_count,\n    ROUND(SUM(size_bytes) / 1073741824.0, 2) AS total_gb\nFROM files\nWHERE is_dir = 0\nGROUP BY category\nORDER BY total_gb DESC;",
    },
    StarterQuery {
        title: "Largest on A: & E:",
        description: "Top 30 biggest files on A: and E:",
        sql: "SELECT\n    name,\n    drive,\n    category,\n    ROUND(size_bytes / 1073741824.0, 2) AS size_gb,\n    parent_dir\nFROM files\nWHERE is_dir = 0 AND drive IN ('A:', 'E:')\nORDER BY size_bytes DESC\nLIMIT 30;",
    },
    StarterQuery {
        title: "Same-Size Files",
        description: "Quick SQL peek at potential duplicates (>1 MB)",
        sql: "SELECT\n    size_bytes,\n    ROUND(size_bytes / 1048576.0, 2) AS size_mb,\n    COUNT(*) AS copies\nFROM files\nWHERE is_dir = 0 AND size_bytes > 1048576\nGROUP BY size_bytes\nHAVING COUNT(*) > 1\nORDER BY size_bytes * COUNT(*) DESC\nLIMIT 30;",
    },
    StarterQuery {
        title: "Confirmed Duplicates",
        description: "Exact matches found by the Duplicate Scanner",
        sql: "SELECT\n    COUNT(*) AS copies,\n    ROUND(MAX(size_bytes) / 1048576.0, 2) AS each_mb,\n    ROUND((COUNT(*) - 1) * MAX(size_bytes) / 1048576.0, 2) AS wasted_mb,\n    GROUP_CONCAT(drive || '\\' || name, ' | ') AS files\nFROM files\nWHERE full_hash IS NOT NULL\nGROUP BY full_hash\nHAVING COUNT(*) > 1\nORDER BY wasted_mb DESC\nLIMIT 30;",
    },
];

pub struct HanapApp {
    config: AppConfig,
    db: Option<Database>,
    active_tab: ActiveTab,

    // Search state
    query: SearchQuery,
    results: Vec<FileRecord>,
    selected_file_id: Option<i64>,
    search_dirty: bool,
    focus_search_once: bool,

    // Texture cache for thumbnails & previews (keyed by image path)
    textures: HashMap<String, TextureHandle>,
    failed_textures: HashSet<String>,
    probing_ids: HashSet<i64>,

    // Duplicates state
    duplicate_groups: Vec<DuplicateGroup>,
    selected_dup_group: Option<usize>,
    dup_scanning: bool,
    dup_progress_text: String,

    // SQL Playground state
    sql_input: String,
    sql_result: Option<SqlQueryResult>,
    sql_error: Option<String>,

    // Drives & Settings state
    drive_stats: Vec<DriveStats>,
    total_files: i64,
    total_videos: i64,
    pending_videos: i64,
    new_drive_path: String,
    new_drive_label: String,
    new_drive_archive: bool,
    ffmpeg_status: (bool, bool),

    // Background workers & live watcher
    bg_tx: Sender<BgEvent>,
    bg_rx: Receiver<BgEvent>,
    _watcher: Option<RecommendedWatcher>,
    video_batch_running: bool,
    video_batch_cancel: Arc<AtomicBool>,
    status_line: String,

    // Seasonal flourish
    flourish: SeasonalFlourish,
}

impl HanapApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());

        let config = AppConfig::load();
        let _ = config.ensure_data_dirs();

        let (bg_tx, bg_rx) = crossbeam_channel::unbounded();

        let db = match Database::open(&config.db_path()) {
            Ok(d) => {
                let _ = d.sync_drive_configs(&config.drives);
                Some(d)
            }
            Err(e) => {
                eprintln!("Database error: {}", e);
                None
            }
        };

        let watch_roots: Vec<String> = config
            .drives
            .iter()
            .filter(|d| !d.is_archive && d.watch_enabled)
            .map(|d| d.root_path.clone())
            .collect();

        let watcher = start_live_watcher(
            config.db_path(),
            watch_roots,
            config.ignored_folder_names.clone(),
            bg_tx.clone(),
        );

        let ffmpeg_status = check_ffmpeg_available(&config.ffmpeg_dir);

        let mut app = Self {
            config,
            db,
            active_tab: ActiveTab::Search,
            query: SearchQuery::default(),
            results: Vec::new(),
            selected_file_id: None,
            search_dirty: true,
            focus_search_once: true,
            textures: HashMap::new(),
            failed_textures: HashSet::new(),
            probing_ids: HashSet::new(),
            duplicate_groups: Vec::new(),
            selected_dup_group: None,
            dup_scanning: false,
            dup_progress_text: String::new(),
            sql_input: STARTER_QUERIES[0].sql.to_string(),
            sql_result: None,
            sql_error: None,
            drive_stats: Vec::new(),
            total_files: 0,
            total_videos: 0,
            pending_videos: 0,
            new_drive_path: String::new(),
            new_drive_label: String::new(),
            new_drive_archive: false,
            ffmpeg_status,
            bg_tx,
            bg_rx,
            _watcher: watcher,
            video_batch_running: false,
            video_batch_cancel: Arc::new(AtomicBool::new(false)),
            status_line: "Ready — open Drives & Settings to scan your drives.".to_string(),
            flourish: SeasonalFlourish::new(),
        };

        app.refresh_stats();
        app.refresh_search();
        if let Some(ref db) = app.db {
            if let Ok(groups) = load_duplicate_groups(db, (app.config.duplicate_min_kb * 1024) as i64)
            {
                app.duplicate_groups = groups;
            }
        }
        app
    }

    fn refresh_stats(&mut self) {
        if let Some(ref db) = self.db {
            let (f, v, p) = db.total_counts();
            self.total_files = f;
            self.total_videos = v;
            self.pending_videos = p;
            if let Ok(stats) = db.get_drive_stats() {
                self.drive_stats = stats;
            }
        }
    }

    fn refresh_search(&mut self) {
        if let Some(ref db) = self.db {
            match db.search(&self.query) {
                Ok(rows) => {
                    self.results = rows;
                }
                Err(e) => {
                    self.status_line = format!("Search error: {}", e);
                }
            }
        }
        self.search_dirty = false;
    }

    fn process_bg_events(&mut self) {
        let mut need_refresh = false;
        let mut need_stats = false;

        while let Ok(ev) = self.bg_rx.try_recv() {
            match ev {
                BgEvent::ScanProgress { drive, scanned } => {
                    self.status_line = format!("Scanning {} — {} items indexed...", drive, scanned);
                }
                BgEvent::ScanFinished {
                    drive,
                    total_indexed,
                    removed,
                } => {
                    self.status_line = format!(
                        "Finished scanning {}: {} items ({} stale entries cleaned).",
                        drive, total_indexed, removed
                    );
                    need_refresh = true;
                    need_stats = true;
                }
                BgEvent::VideoProbed { file_id, .. } => {
                    self.probing_ids.remove(&file_id);
                    need_refresh = true;
                    need_stats = true;
                }
                BgEvent::VideoBatchProgress {
                    processed,
                    remaining,
                } => {
                    if remaining == 0 {
                        self.video_batch_running = false;
                        self.status_line = format!(
                            "Video preview scan complete ({} videos processed).",
                            processed
                        );
                    } else {
                        self.status_line = format!(
                            "Reading video lengths & previews: {} done, {} remaining...",
                            processed, remaining
                        );
                    }
                    need_refresh = true;
                    need_stats = true;
                }
                BgEvent::DuplicateProgress { stage, done, total } => {
                    self.dup_progress_text = format!("{} ({}/{})", stage, done, total);
                    self.status_line = self.dup_progress_text.clone();
                }
                BgEvent::DuplicateFinished { groups } => {
                    self.dup_scanning = false;
                    let total_wasted: i64 = groups.iter().map(|g| g.wasted_bytes()).sum();
                    self.status_line = format!(
                        "Duplicate scan complete: {} groups ({} recoverable).",
                        groups.len(),
                        format_bytes(total_wasted)
                    );
                    self.dup_progress_text.clear();
                    self.duplicate_groups = groups;
                    self.selected_dup_group = if self.duplicate_groups.is_empty() {
                        None
                    } else {
                        Some(0)
                    };
                }
                BgEvent::WatcherChanged => {
                    need_refresh = true;
                    need_stats = true;
                }
                BgEvent::StatusMessage(msg) => {
                    self.status_line = msg;
                }
            }
        }

        if need_stats {
            self.refresh_stats();
        }
        if need_refresh {
            self.refresh_search();
        }
    }

    fn get_or_load_texture(&mut self, ctx: &Context, image_path: &str) -> Option<TextureHandle> {
        if let Some(tex) = self.textures.get(image_path) {
            return Some(tex.clone());
        }
        if self.failed_textures.contains(image_path) {
            return None;
        }
        // Keep texture cache bounded so RAM stays low
        if self.textures.len() > 250 {
            self.textures.clear();
        }
        match load_preview_color_image(Path::new(image_path)) {
            Some(img) => {
                let handle = ctx.load_texture(image_path, img, egui::TextureOptions::LINEAR);
                self.textures.insert(image_path.to_string(), handle.clone());
                Some(handle)
            }
            None => {
                self.failed_textures.insert(image_path.to_string());
                None
            }
        }
    }

    fn request_video_probe(&mut self, file: &FileRecord) {
        if file.category != "video" || self.probing_ids.contains(&file.id) {
            return;
        }
        self.probing_ids.insert(file.id);
        probe_single_video_in_background(
            self.config.db_path(),
            self.config.thumbs_dir(),
            self.config.ffmpeg_dir.clone(),
            file.id,
            file.path.clone(),
            self.bg_tx.clone(),
        );
    }

    fn trigger_scan_drive(&mut self, root_path: String) {
        self.status_line = format!("Starting scan on {}...", root_path);
        scan_drive_in_background(
            self.config.db_path(),
            root_path,
            self.config.ignored_folder_names.clone(),
            self.bg_tx.clone(),
        );
    }

    fn start_video_batch_probe(&mut self) {
        if self.video_batch_running {
            return;
        }
        self.video_batch_cancel.store(false, Ordering::Relaxed);
        self.video_batch_running = true;
        self.status_line = "Reading video lengths & generating previews in background...".to_string();
        probe_pending_videos_in_background(
            self.config.db_path(),
            self.config.thumbs_dir(),
            self.config.ffmpeg_dir.clone(),
            self.video_batch_cancel.clone(),
            self.bg_tx.clone(),
        );
    }

    fn trash_and_forget(&mut self, path: &str) {
        match move_to_recycle_bin(path) {
            Ok(()) => {
                if let Some(ref db) = self.db {
                    let _ = db.delete_by_path(path);
                }
                self.status_line = format!("Moved to Recycle Bin: {}", path);
                self.refresh_stats();
                self.refresh_search();
                if let Some(ref db) = self.db {
                    if let Ok(groups) =
                        load_duplicate_groups(db, (self.config.duplicate_min_kb * 1024) as i64)
                    {
                        self.duplicate_groups = groups;
                    }
                }
            }
            Err(e) => {
                self.status_line = e;
            }
        }
    }

    fn restart_watcher(&mut self) {
        let watch_roots: Vec<String> = self
            .config
            .drives
            .iter()
            .filter(|d| !d.is_archive && d.watch_enabled)
            .map(|d| d.root_path.clone())
            .collect();
        self._watcher = start_live_watcher(
            self.config.db_path(),
            watch_roots,
            self.config.ignored_folder_names.clone(),
            self.bg_tx.clone(),
        );
    }
}

impl eframe::App for HanapApp {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        self.process_bg_events();

        if self.search_dirty {
            self.refresh_search();
        }

        // Ctrl+F jumps straight to the search box from anywhere
        if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::F)) {
            self.active_tab = ActiveTab::Search;
            self.focus_search_once = true;
        }

        // Top Navigation Bar
        egui::TopBottomPanel::top("top_nav").show(ctx, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("HANAP")
                        .strong()
                        .size(18.0)
                        .color(Color32::from_rgb(125, 200, 255)),
                );
                ui.separator();

                ui.selectable_value(&mut self.active_tab, ActiveTab::Search, "🔍 Search");
                ui.selectable_value(
                    &mut self.active_tab,
                    ActiveTab::Duplicates,
                    format!("♊ Duplicates ({})", self.duplicate_groups.len()),
                );
                ui.selectable_value(
                    &mut self.active_tab,
                    ActiveTab::SqlPlayground,
                    "🗄 SQL Playground",
                );
                ui.selectable_value(
                    &mut self.active_tab,
                    ActiveTab::DrivesAndSettings,
                    "⚙ Drives & Settings",
                );

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let prev_flourish = self.config.flourish_mode;
                    egui::ComboBox::from_label("✨")
                        .selected_text(self.config.flourish_mode.label())
                        .show_ui(ui, |ui| {
                            for m in FlourishMode::ALL {
                                ui.selectable_value(&mut self.config.flourish_mode, m, m.label());
                            }
                        });
                    if self.config.flourish_mode != prev_flourish {
                        let _ = self.config.save();
                    }

                    ui.separator();
                    ui.label(
                        RichText::new(format!(
                            "{} files  |  {} videos",
                            self.total_files, self.total_videos
                        ))
                        .small()
                        .color(Color32::LIGHT_GRAY),
                    );
                });
            });
            ui.add_space(4.0);
        });

        // Bottom Status Bar
        egui::TopBottomPanel::bottom("bottom_status").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(&self.status_line).small());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self.pending_videos > 0 && !self.video_batch_running {
                        if ui
                            .small_button(format!(
                                "Generate {} video previews",
                                self.pending_videos
                            ))
                            .clicked()
                        {
                            self.start_video_batch_probe();
                        }
                    } else if self.video_batch_running {
                        if ui.small_button("Stop preview scan").clicked() {
                            self.video_batch_cancel.store(true, Ordering::Relaxed);
                            self.video_batch_running = false;
                        }
                    }
                });
            });
        });

        // Main Content Area
        match self.active_tab {
            ActiveTab::Search => self.ui_search_tab(ctx),
            ActiveTab::Duplicates => self.ui_duplicates_tab(ctx),
            ActiveTab::SqlPlayground => self.ui_sql_tab(ctx),
            ActiveTab::DrivesAndSettings => self.ui_settings_tab(ctx),
        }

        // Paint lightweight seasonal flourish on top (non-interactive, 0% CPU when Off)
        self.flourish.paint(ctx, self.config.flourish_mode);
    }
}

impl HanapApp {
    fn ui_search_tab(&mut self, ctx: &Context) {
        // Right Preview Side Panel (in List + Preview mode)
        if self.config.view_mode == ViewMode::ListWithPreview {
            egui::SidePanel::right("preview_panel")
                .resizable(true)
                .default_width(360.0)
                .min_width(260.0)
                .show(ctx, |ui| {
                    self.ui_preview_pane(ctx, ui);
                });
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            // Search input row
            ui.horizontal(|ui| {
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut self.query.text)
                        .hint_text("Search files, videos, or folders... (e.g. vacation 2024 mp4)")
                        .desired_width(ui.available_width() - 75.0),
                );
                if self.focus_search_once {
                    resp.request_focus();
                    self.focus_search_once = false;
                }
                if resp.changed() {
                    self.search_dirty = true;
                }
                if ui.button("Clear").clicked() && !self.query.text.is_empty() {
                    self.query.text.clear();
                    self.search_dirty = true;
                }
            });

            ui.add_space(6.0);

            // Filter & Sort Row
            ui.horizontal_wrapped(|ui| {
                for cat in FileCategory::ALL_FILTERS {
                    if ui
                        .selectable_label(self.query.category == cat, cat.label())
                        .clicked()
                    {
                        self.query.category = cat;
                        self.search_dirty = true;
                    }
                }

                ui.separator();

                if ui
                    .selectable_label(self.query.drive_filter.is_none(), "All Drives")
                    .clicked()
                {
                    self.query.drive_filter = None;
                    self.search_dirty = true;
                }

                let drive_codes: Vec<(String, bool)> = self
                    .config
                    .drives
                    .iter()
                    .map(|d| (extract_drive_label(Path::new(&d.root_path)), d.is_archive))
                    .collect();

                for (code, is_archive) in drive_codes {
                    let selected = self.query.drive_filter.as_deref() == Some(code.as_str());
                    let label = if is_archive {
                        format!("{} (Arch)", code)
                    } else {
                        code.clone()
                    };
                    if ui.selectable_label(selected, label).clicked() {
                        self.query.drive_filter = Some(code);
                        self.search_dirty = true;
                    }
                }

                ui.separator();

                let prev_sort = self.query.sort_field;
                egui::ComboBox::from_label("Sort")
                    .selected_text(self.query.sort_field.label())
                    .show_ui(ui, |ui| {
                        for sf in [
                            SortField::Name,
                            SortField::Duration,
                            SortField::Size,
                            SortField::Modified,
                            SortField::Resolution,
                        ] {
                            ui.selectable_value(&mut self.query.sort_field, sf, sf.label());
                        }
                    });
                if self.query.sort_field != prev_sort {
                    self.search_dirty = true;
                }

                if ui.button(self.query.sort_order.arrow()).clicked() {
                    self.query.sort_order = self.query.sort_order.toggle();
                    self.search_dirty = true;
                }

                ui.separator();

                let prev_view = self.config.view_mode;
                ui.selectable_value(
                    &mut self.config.view_mode,
                    ViewMode::ListWithPreview,
                    "☰ List",
                );
                ui.selectable_value(
                    &mut self.config.view_mode,
                    ViewMode::ThumbnailGrid,
                    "▦ Grid",
                );
                if self.config.view_mode != prev_view {
                    let _ = self.config.save();
                }
            });

            ui.separator();

            if self.total_files == 0 {
                ui.vertical_centered(|ui| {
                    ui.add_space(60.0);
                    ui.heading("Welcome to Hanap");
                    ui.add_space(8.0);
                    ui.label("No files are indexed yet. Go to Drives & Settings to scan your A:, E:, or B: drives.");
                    ui.add_space(12.0);
                    if ui.button("Open Drives & Settings").clicked() {
                        self.active_tab = ActiveTab::DrivesAndSettings;
                    }
                });
                return;
            }

            if self.results.is_empty() {
                ui.vertical_centered(|ui| {
                    ui.add_space(40.0);
                    ui.label("No matching files found.");
                });
                return;
            }

            match self.config.view_mode {
                ViewMode::ListWithPreview => self.ui_results_list(ui),
                ViewMode::ThumbnailGrid => self.ui_results_grid(ctx, ui),
            }
        });
    }

    fn ui_results_list(&mut self, ui: &mut egui::Ui) {
        // Column header
        ui.horizontal(|ui| {
            let avail = ui.available_width();
            let name_w = (avail - 340.0).max(200.0);
            ui.add_sized([name_w, 20.0], egui::Label::new(RichText::new("Name").strong()));
            ui.add_sized([50.0, 20.0], egui::Label::new(RichText::new("Drive").strong()));
            ui.add_sized([75.0, 20.0], egui::Label::new(RichText::new("Length").strong()));
            ui.add_sized([80.0, 20.0], egui::Label::new(RichText::new("Size").strong()));
            ui.add_sized([120.0, 20.0], egui::Label::new(RichText::new("Modified").strong()));
        });
        ui.separator();

        let row_height = 24.0;
        let total_rows = self.results.len();
        let mut clicked_id: Option<i64> = None;
        let mut double_clicked_path: Option<String> = None;
        let mut probe_candidate: Option<FileRecord> = None;

        ui.push_id("search_results_list", |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show_rows(ui, row_height, total_rows, |ui, row_range| {
                    let avail = ui.available_width();
                    let name_w = (avail - 340.0).max(200.0);

                    for idx in row_range {
                        let rec = &self.results[idx];
                        let is_selected = self.selected_file_id == Some(rec.id);

                        let resp = ui
                            .horizontal(|ui| {
                                let icon = match rec.category.as_str() {
                                    "video" => "🎬",
                                    "image" => "🖼",
                                    "audio" => "🎵",
                                    "folder" => "📁",
                                    "archive" => "📦",
                                    "document" => "📄",
                                    _ => "•",
                                };
                                let label_text = format!("{} {}", icon, rec.name);
                                let sel = ui.add_sized(
                                    [name_w, row_height],
                                    egui::SelectableLabel::new(is_selected, label_text),
                                );
                                ui.add_sized([50.0, row_height], egui::Label::new(&rec.drive));
                                ui.add_sized(
                                    [75.0, row_height],
                                    egui::Label::new(format_duration(rec.duration_sec)),
                                );
                                ui.add_sized(
                                    [80.0, row_height],
                                    egui::Label::new(if rec.is_dir {
                                        "—".to_string()
                                    } else {
                                        format_bytes(rec.size_bytes)
                                    }),
                                );
                                ui.add_sized(
                                    [120.0, row_height],
                                    egui::Label::new(format_timestamp(rec.modified_ts)),
                                );
                                sel
                            })
                            .inner;

                        if resp.clicked() {
                            clicked_id = Some(rec.id);
                            if rec.category == "video" && rec.thumb_path.is_none() {
                                probe_candidate = Some(rec.clone());
                            }
                        }
                        if resp.double_clicked() {
                            double_clicked_path = Some(rec.path.clone());
                        }
                    }
                });
        });

        if let Some(id) = clicked_id {
            self.selected_file_id = Some(id);
        }
        if let Some(file) = probe_candidate {
            self.request_video_probe(&file);
        }
        if let Some(path) = double_clicked_path {
            if let Err(e) = open_file(&path) {
                self.status_line = e;
            }
        }
    }

    fn ui_results_grid(&mut self, ctx: &Context, ui: &mut egui::Ui) {
        let card_w = 220.0;
        let card_h = 195.0;
        let spacing = 10.0;
        let cols = ((ui.available_width() / (card_w + spacing)).floor() as usize).max(1);
        let total_rows = (self.results.len() + cols - 1) / cols;

        let mut probe_queue: Vec<FileRecord> = Vec::new();
        let mut open_path: Option<String> = None;
        let mut reveal_path: Option<String> = None;

        // Snapshot visible range by cloning indices only for visible rows
        ui.push_id("search_results_grid", |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show_rows(ui, card_h + spacing, total_rows, |ui, row_range| {
                    for row_idx in row_range {
                        ui.horizontal(|ui| {
                            for col_idx in 0..cols {
                                let idx = row_idx * cols + col_idx;
                                if idx >= self.results.len() {
                                    break;
                                }
                                let rec = self.results[idx].clone();
                                let is_selected = self.selected_file_id == Some(rec.id);

                                let frame_fill = if is_selected {
                                    Color32::from_rgb(38, 62, 92)
                                } else {
                                    Color32::from_rgb(30, 33, 40)
                                };

                                egui::Frame::none()
                                    .fill(frame_fill)
                                    .rounding(6.0)
                                    .inner_margin(6.0)
                                    .show(ui, |ui| {
                                        ui.set_width(card_w - 12.0);
                                        ui.set_height(card_h - 12.0);

                                        let preview_path = if rec.category == "video" {
                                            if rec.thumb_path.is_none()
                                                && probe_queue.len() < 3
                                                && !self.probing_ids.contains(&rec.id)
                                                && rec.probe_status.as_deref() != Some("failed")
                                            {
                                                probe_queue.push(rec.clone());
                                            }
                                            rec.thumb_path.clone()
                                        } else if rec.category == "image" {
                                            Some(rec.path.clone())
                                        } else {
                                            None
                                        };

                                        // Preview box
                                        let thumb_size = Vec2::new(card_w - 12.0, 118.0);
                                        if let Some(p) = preview_path {
                                            if let Some(tex) = self.get_or_load_texture(ctx, &p) {
                                                let img_size = fit_aspect(tex.size_vec2(), thumb_size);
                                                ui.centered_and_justified(|ui| {
                                                    let resp = ui.add(
                                                        egui::Image::new(
                                                            egui::load::SizedTexture::new(
                                                                tex.id(),
                                                                img_size,
                                                            ),
                                                        )
                                                        .sense(egui::Sense::click()),
                                                    );
                                                    if resp.clicked() {
                                                        self.selected_file_id = Some(rec.id);
                                                    }
                                                    if resp.double_clicked() {
                                                        open_path = Some(rec.path.clone());
                                                    }
                                                });
                                            } else {
                                                ui.allocate_ui(thumb_size, |ui| {
                                                    ui.centered_and_justified(|ui| {
                                                        ui.label("Loading preview...");
                                                    });
                                                });
                                            }
                                        } else {
                                            ui.allocate_ui(thumb_size, |ui| {
                                                ui.centered_and_justified(|ui| {
                                                    let placeholder = match rec.category.as_str() {
                                                        "video" => "🎬 Video",
                                                        "audio" => "🎵 Audio",
                                                        "folder" => "📁 Folder",
                                                        "document" => "📄 Document",
                                                        "archive" => "📦 Archive",
                                                        _ => "File",
                                                    };
                                                    if ui.button(placeholder).clicked() {
                                                        self.selected_file_id = Some(rec.id);
                                                    }
                                                });
                                            });
                                        }

                                        ui.add_space(4.0);
                                        let short_name = truncate_str(&rec.name, 28);
                                        if ui
                                            .link(RichText::new(short_name).strong().small())
                                            .on_hover_text(&rec.path)
                                            .clicked()
                                        {
                                            open_path = Some(rec.path.clone());
                                        }
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new(format!(
                                                    "{} • {}",
                                                    rec.drive,
                                                    format_bytes(rec.size_bytes)
                                                ))
                                                .small()
                                                .color(Color32::LIGHT_GRAY),
                                            );
                                            if rec.duration_sec.is_some() {
                                                ui.label(
                                                    RichText::new(format_duration(rec.duration_sec))
                                                        .small()
                                                        .color(Color32::from_rgb(130, 215, 255)),
                                                );
                                            }
                                            if ui.small_button("📂").on_hover_text("Open folder").clicked() {
                                                reveal_path = Some(rec.path.clone());
                                            }
                                        });
                                    });
                            }
                        });
                        ui.add_space(4.0);
                    }
                });
        });

        for file in probe_queue {
            self.request_video_probe(&file);
        }
        if let Some(p) = open_path {
            if let Err(e) = open_file(&p) {
                self.status_line = e;
            }
        }
        if let Some(p) = reveal_path {
            if let Err(e) = reveal_in_folder(&p) {
                self.status_line = e;
            }
        }
    }

    fn ui_preview_pane(&mut self, ctx: &Context, ui: &mut egui::Ui) {
        ui.heading("Preview");
        ui.separator();

        let selected = self
            .selected_file_id
            .and_then(|id| self.results.iter().find(|r| r.id == id).cloned());

        let Some(rec) = selected else {
            ui.add_space(30.0);
            ui.label(
                RichText::new("Click any file or video to see its preview frame and details.")
                    .color(Color32::GRAY),
            );
            return;
        };

        let preview_path = if rec.category == "video" {
            rec.thumb_path.clone()
        } else if rec.category == "image" {
            Some(rec.path.clone())
        } else {
            None
        };

        let box_w = (ui.available_width() - 8.0).max(200.0);
        let max_size = Vec2::new(box_w, 220.0);

        if let Some(p) = preview_path {
            if let Some(tex) = self.get_or_load_texture(ctx, &p) {
                let sz = fit_aspect(tex.size_vec2(), max_size);
                ui.image(egui::load::SizedTexture::new(tex.id(), sz));
            } else {
                ui.label("Could not load preview image.");
            }
        } else if rec.category == "video" {
            if self.probing_ids.contains(&rec.id) {
                ui.label("Grabbing video frame...");
            } else if !self.ffmpeg_status.0 {
                ui.colored_label(
                    Color32::from_rgb(255, 195, 100),
                    "FFmpeg not found — set FFmpeg path in Drives & Settings to enable video frames.",
                );
            } else if ui.button("Grab Preview Frame Now").clicked() {
                self.request_video_probe(&rec);
            }
        } else {
            ui.label(
                RichText::new(format!("No visual preview for {} files.", rec.category))
                    .color(Color32::GRAY),
            );
        }

        ui.add_space(8.0);
        ui.label(RichText::new(&rec.name).strong().size(15.0));
        ui.add_space(4.0);

        egui::Grid::new("preview_meta_grid")
            .num_columns(2)
            .spacing([12.0, 4.0])
            .show(ui, |ui| {
                ui.label(RichText::new("Drive:").strong());
                ui.label(&rec.drive);
                ui.end_row();

                ui.label(RichText::new("Category:").strong());
                ui.label(&rec.category);
                ui.end_row();

                ui.label(RichText::new("Size:").strong());
                ui.label(format_bytes(rec.size_bytes));
                ui.end_row();

                if rec.category == "video" {
                    ui.label(RichText::new("Length:").strong());
                    ui.label(format_duration(rec.duration_sec));
                    ui.end_row();

                    ui.label(RichText::new("Resolution:").strong());
                    ui.label(format_resolution(rec.width, rec.height));
                    ui.end_row();

                    if let Some(ref codec) = rec.codec {
                        ui.label(RichText::new("Codec:").strong());
                        ui.label(codec);
                        ui.end_row();
                    }
                }

                ui.label(RichText::new("Modified:").strong());
                ui.label(format_timestamp(rec.modified_ts));
                ui.end_row();
            });

        ui.add_space(6.0);
        ui.label(RichText::new("Folder:").strong());
        ui.label(RichText::new(&rec.parent_dir).small().color(Color32::LIGHT_GRAY));

        ui.add_space(12.0);
        ui.horizontal_wrapped(|ui| {
            if ui.button("▶ Open").clicked() {
                if let Err(e) = open_file(&rec.path) {
                    self.status_line = e;
                }
            }
            if ui.button("📂 Show in Explorer").clicked() {
                if let Err(e) = reveal_in_folder(&rec.path) {
                    self.status_line = e;
                }
            }
            if rec.category == "video" && ui.button("🔄 Refresh Frame").clicked() {
                if let Some(ref tp) = rec.thumb_path {
                    let _ = std::fs::remove_file(tp);
                    self.textures.remove(tp);
                    self.failed_textures.remove(tp);
                }
                self.request_video_probe(&rec);
            }
        });

        ui.add_space(8.0);
        if ui
            .button(RichText::new("🗑 Move to Recycle Bin").color(Color32::from_rgb(255, 130, 130)))
            .clicked()
        {
            let path = rec.path.clone();
            self.trash_and_forget(&path);
        }
    }

    fn ui_duplicates_tab(&mut self, ctx: &Context) {
        let total_wasted: i64 = self.duplicate_groups.iter().map(|g| g.wasted_bytes()).sum();

        egui::TopBottomPanel::top("dup_controls").show(ctx, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label("Min file size (KB):");
                ui.add(egui::DragValue::new(&mut self.config.duplicate_min_kb).range(1..=1_048_576));

                if self.dup_scanning {
                    ui.label(RichText::new(&self.dup_progress_text).color(Color32::YELLOW));
                } else if ui.button("🔍 Scan for Exact Duplicates").clicked() {
                    let _ = self.config.save();
                    self.dup_scanning = true;
                    self.dup_progress_text = "Starting duplicate scan...".to_string();
                    run_duplicate_scan_in_background(
                        self.config.db_path(),
                        self.config.duplicate_min_kb,
                        self.bg_tx.clone(),
                    );
                }

                ui.separator();
                ui.label(
                    RichText::new(format!(
                        "{} groups  •  {} recoverable",
                        self.duplicate_groups.len(),
                        format_bytes(total_wasted)
                    ))
                    .strong(),
                );
            });
            ui.add_space(4.0);
        });

        egui::SidePanel::left("dup_groups_list")
            .resizable(true)
            .default_width(340.0)
            .show(ctx, |ui| {
                ui.heading("Duplicate Groups");
                ui.separator();

                if self.duplicate_groups.is_empty() {
                    ui.label("No duplicates loaded yet. Click 'Scan for Exact Duplicates' above.");
                    return;
                }

                ui.push_id("dup_group_scroll", |ui| {
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            for (idx, group) in self.duplicate_groups.iter().enumerate() {
                                let selected = self.selected_dup_group == Some(idx);
                                let first_name = group
                                    .files
                                    .first()
                                    .map(|f| f.name.as_str())
                                    .unwrap_or("File");
                                let label = format!(
                                    "{} ({} copies • save {})",
                                    truncate_str(first_name, 26),
                                    group.files.len(),
                                    format_bytes(group.wasted_bytes())
                                );
                                if ui.selectable_label(selected, label).clicked() {
                                    self.selected_dup_group = Some(idx);
                                }
                            }
                        });
                });
            });

        egui::CentralPanel::default().show(ctx, |ui| {
            let group_opt = self
                .selected_dup_group
                .and_then(|i| self.duplicate_groups.get(i).cloned());

            let Some(group) = group_opt else {
                ui.label("Select a duplicate group on the left to inspect copies safely.");
                return;
            };

            ui.heading(format!(
                "Exact Match — {} each ({} copies, save {})",
                format_bytes(group.size_bytes),
                group.files.len(),
                format_bytes(group.wasted_bytes())
            ));
            ui.label(
                RichText::new(
                    "Hanap never deletes files automatically. Review the preview and move extras to the Recycle Bin.",
                )
                .small()
                .color(Color32::LIGHT_GRAY),
            );
            ui.separator();

            // Show preview frame from the first file that has one
            if let Some(first) = group.files.first() {
                let preview_path = if first.category == "video" {
                    first.thumb_path.clone()
                } else if first.category == "image" {
                    Some(first.path.clone())
                } else {
                    None
                };
                if let Some(p) = preview_path {
                    if let Some(tex) = self.get_or_load_texture(ctx, &p) {
                        let sz = fit_aspect(tex.size_vec2(), Vec2::new(340.0, 190.0));
                        ui.image(egui::load::SizedTexture::new(tex.id(), sz));
                        ui.add_space(6.0);
                    }
                }
            }

            let mut trash_path: Option<String> = None;

            ui.push_id("dup_copies_scroll", |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for file in &group.files {
                            egui::Frame::none()
                                .fill(Color32::from_rgb(30, 33, 40))
                                .rounding(6.0)
                                .inner_margin(8.0)
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(&file.drive)
                                                .strong()
                                                .color(Color32::from_rgb(130, 215, 255)),
                                        );
                                        ui.label(RichText::new(&file.name).strong());
                                        if file.duration_sec.is_some() {
                                            ui.label(format_duration(file.duration_sec));
                                        }
                                    });
                                    ui.label(
                                        RichText::new(&file.path)
                                            .small()
                                            .color(Color32::LIGHT_GRAY),
                                    );
                                    ui.horizontal(|ui| {
                                        if ui.small_button("▶ Open").clicked() {
                                            let _ = open_file(&file.path);
                                        }
                                        if ui.small_button("📂 Show in Explorer").clicked() {
                                            let _ = reveal_in_folder(&file.path);
                                        }
                                        if ui
                                            .small_button(
                                                RichText::new("🗑 Move to Recycle Bin")
                                                    .color(Color32::from_rgb(255, 130, 130)),
                                            )
                                            .clicked()
                                        {
                                            trash_path = Some(file.path.clone());
                                        }
                                    });
                                });
                            ui.add_space(6.0);
                        }
                    });
            });

            if let Some(p) = trash_path {
                self.trash_and_forget(&p);
            }
        });
    }

    fn ui_sql_tab(&mut self, ctx: &Context) {
        egui::SidePanel::left("sql_sidebar")
            .resizable(true)
            .default_width(270.0)
            .show(ctx, |ui| {
                ui.heading("Starter Queries");
                ui.label(
                    RichText::new("Click any example to load and run it:")
                        .small()
                        .color(Color32::LIGHT_GRAY),
                );
                ui.separator();

                let mut run_now = false;
                for q in STARTER_QUERIES {
                    if ui
                        .button(RichText::new(q.title).strong())
                        .on_hover_text(q.description)
                        .clicked()
                    {
                        self.sql_input = q.sql.to_string();
                        run_now = true;
                    }
                    ui.label(RichText::new(q.description).small().color(Color32::GRAY));
                    ui.add_space(4.0);
                }

                ui.separator();
                ui.heading("Tables Cheat Sheet");
                ui.label(
                    RichText::new(
                        "files:\n  id, path, name, parent_dir,\n  drive, ext, category, is_dir,\n  size_bytes, modified_ts, full_hash\n\nvideos:\n  file_id, duration_sec,\n  width, height, codec, thumb_path\n\ndrives:\n  root_path, label, is_archive,\n  file_count, last_scan_ts",
                    )
                    .monospace()
                    .small(),
                );

                if run_now {
                    self.execute_playground_sql();
                }
            });

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.heading("SQL Playground");
                ui.label(
                    RichText::new("  (Read-Only Safe Mode — cannot modify or delete your index)")
                        .small()
                        .color(Color32::from_rgb(130, 225, 160)),
                );
            });

            ui.add(
                egui::TextEdit::multiline(&mut self.sql_input)
                    .code_editor()
                    .desired_rows(8)
                    .desired_width(f32::INFINITY),
            );

            ui.add_space(4.0);
            let run_hotkey = ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Enter));
            ui.horizontal(|ui| {
                if ui.button("▶ Run Query (Ctrl+Enter)").clicked() || run_hotkey {
                    self.execute_playground_sql();
                }
                if let Some(ref res) = self.sql_result {
                    ui.label(
                        RichText::new(format!(
                            "{} rows in {:.1} ms (capped at 1,000 rows)",
                            res.rows.len(),
                            res.elapsed_ms
                        ))
                        .small()
                        .color(Color32::LIGHT_GRAY),
                    );
                }
            });

            ui.separator();

            if let Some(ref err) = self.sql_error {
                ui.colored_label(Color32::from_rgb(255, 120, 120), err);
                return;
            }

            if let Some(ref res) = self.sql_result {
                if res.columns.is_empty() {
                    ui.label("Query returned no columns.");
                    return;
                }
                ui.push_id("sql_results_scroll", |ui| {
                    egui::ScrollArea::both()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            egui::Grid::new("sql_output_grid")
                                .striped(true)
                                .spacing([16.0, 4.0])
                                .show(ui, |ui| {
                                    for col in &res.columns {
                                        ui.label(RichText::new(col).strong());
                                    }
                                    ui.end_row();

                                    for row in &res.rows {
                                        for cell in row {
                                            ui.label(cell);
                                        }
                                        ui.end_row();
                                    }
                                });
                        });
                });
            }
        });
    }

    fn execute_playground_sql(&mut self) {
        match Database::run_readonly_sql(&self.config.db_path(), &self.sql_input) {
            Ok(res) => {
                self.sql_result = Some(res);
                self.sql_error = None;
            }
            Err(e) => {
                self.sql_error = Some(e);
            }
        }
    }

    fn ui_settings_tab(&mut self, ctx: &Context) {
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.push_id("settings_scroll", |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.heading("Drives & Indexing");
                    ui.label(
                        RichText::new(
                            "Mark archive drives (like B:\\) as Archive so Hanap keeps them searchable without constantly rescanning or spinning them up.",
                        )
                        .small()
                        .color(Color32::LIGHT_GRAY),
                    );
                    ui.add_space(6.0);

                    ui.horizontal(|ui| {
                        if ui.button("🔄 Scan All Active Drives").clicked() {
                            let active: Vec<String> = self
                                .config
                                .drives
                                .iter()
                                .filter(|d| !d.is_archive)
                                .map(|d| d.root_path.clone())
                                .collect();
                            for root in active {
                                self.trigger_scan_drive(root);
                            }
                        }
                        if ui.button("🎬 Scan Video Lengths & Previews").clicked() {
                            self.start_video_batch_probe();
                        }
                    });

                    ui.add_space(8.0);

                    let mut scan_now: Option<String> = None;
                    let mut remove_idx: Option<usize> = None;
                    let mut changed = false;

                    egui::Grid::new("drives_grid")
                        .striped(true)
                        .spacing([14.0, 6.0])
                        .show(ui, |ui| {
                            ui.label(RichText::new("Path").strong());
                            ui.label(RichText::new("Label").strong());
                            ui.label(RichText::new("Archive").strong());
                            ui.label(RichText::new("Live Watch").strong());
                            ui.label(RichText::new("Indexed").strong());
                            ui.label(RichText::new("Actions").strong());
                            ui.end_row();

                            for (idx, drv) in self.config.drives.iter_mut().enumerate() {
                                ui.label(RichText::new(&drv.root_path).strong());
                                ui.label(&drv.label);
                                if ui.checkbox(&mut drv.is_archive, "").changed() {
                                    if drv.is_archive {
                                        drv.watch_enabled = false;
                                    }
                                    changed = true;
                                }
                                if ui
                                    .add_enabled(
                                        !drv.is_archive,
                                        egui::Checkbox::new(&mut drv.watch_enabled, ""),
                                    )
                                    .changed()
                                {
                                    changed = true;
                                }

                                let stat_text = self
                                    .drive_stats
                                    .iter()
                                    .find(|s| s.root_path == drv.root_path)
                                    .map(|s| {
                                        format!(
                                            "{} files ({})",
                                            s.file_count,
                                            format_bytes(s.total_bytes)
                                        )
                                    })
                                    .unwrap_or_else(|| "Not scanned yet".to_string());
                                ui.label(stat_text);

                                ui.horizontal(|ui| {
                                    if ui.small_button("Scan Now").clicked() {
                                        scan_now = Some(drv.root_path.clone());
                                    }
                                    if ui.small_button("Remove").clicked() {
                                        remove_idx = Some(idx);
                                    }
                                });
                                ui.end_row();
                            }
                        });

                    if let Some(idx) = remove_idx {
                        self.config.drives.remove(idx);
                        changed = true;
                    }
                    if changed {
                        let _ = self.config.save();
                        if let Some(ref db) = self.db {
                            let _ = db.sync_drive_configs(&self.config.drives);
                        }
                        self.restart_watcher();
                        self.refresh_stats();
                    }
                    if let Some(root) = scan_now {
                        self.trigger_scan_drive(root);
                    }

                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        ui.label("Add drive/folder:");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.new_drive_path)
                                .hint_text(r"e.g. D:\ or E:\Videos")
                                .desired_width(180.0),
                        );
                        ui.add(
                            egui::TextEdit::singleline(&mut self.new_drive_label)
                                .hint_text("Label")
                                .desired_width(120.0),
                        );
                        ui.checkbox(&mut self.new_drive_archive, "Archive");
                        if ui.button("Add").clicked() && !self.new_drive_path.trim().is_empty() {
                            let path = self.new_drive_path.trim().to_string();
                            let label = if self.new_drive_label.trim().is_empty() {
                                path.clone()
                            } else {
                                self.new_drive_label.trim().to_string()
                            };
                            self.config.drives.push(DriveConfig {
                                root_path: path,
                                label,
                                is_archive: self.new_drive_archive,
                                watch_enabled: !self.new_drive_archive,
                            });
                            self.new_drive_path.clear();
                            self.new_drive_label.clear();
                            self.new_drive_archive = false;
                            let _ = self.config.save();
                            if let Some(ref db) = self.db {
                                let _ = db.sync_drive_configs(&self.config.drives);
                            }
                            self.restart_watcher();
                            self.refresh_stats();
                        }
                    });

                    ui.add_space(16.0);
                    ui.separator();
                    ui.heading("Storage & Video Tools (Never uses C:\\ by default)");
                    ui.add_space(6.0);

                    egui::Grid::new("paths_grid")
                        .num_columns(2)
                        .spacing([12.0, 8.0])
                        .show(ui, |ui| {
                            ui.label("Database & Thumbnail Cache folder:");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.config.data_dir)
                                    .desired_width(360.0),
                            );
                            ui.end_row();

                            ui.label("FFmpeg / FFprobe folder (optional):");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.config.ffmpeg_dir)
                                    .hint_text(r"Leave blank for PATH, or e.g. E:\dev\Programs\ffmpeg\bin")
                                    .desired_width(360.0),
                            );
                            ui.end_row();
                        });

                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        let ff_ok = self.ffmpeg_status.0 && self.ffmpeg_status.1;
                        let ff_text = if ff_ok {
                            "✔ FFmpeg & FFprobe detected (video lengths + single-frame previews ready)"
                        } else {
                            "⚠ FFmpeg/FFprobe not found yet (set folder above or add to PATH)"
                        };
                        ui.colored_label(
                            if ff_ok {
                                Color32::from_rgb(120, 225, 145)
                            } else {
                                Color32::from_rgb(255, 195, 100)
                            },
                            ff_text,
                        );
                    });

                    ui.add_space(8.0);
                    if ui.button("💾 Save Settings & Re-check Tools").clicked() {
                        let _ = self.config.ensure_data_dirs();
                        let _ = self.config.save();
                        self.ffmpeg_status = check_ffmpeg_available(&self.config.ffmpeg_dir);
                        if let Ok(d) = Database::open(&self.config.db_path()) {
                            let _ = d.sync_drive_configs(&self.config.drives);
                            self.db = Some(d);
                        }
                        self.refresh_stats();
                        self.refresh_search();
                        self.status_line = "Settings saved.".to_string();
                    }
                });
            });
        });
    }
}

fn fit_aspect(src: Vec2, max_box: Vec2) -> Vec2 {
    if src.x <= 0.0 || src.y <= 0.0 {
        return max_box;
    }
    let scale = (max_box.x / src.x).min(max_box.y / src.y).min(1.0);
    Vec2::new((src.x * scale).max(1.0), (src.y * scale).max(1.0))
}

fn truncate_str(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}
