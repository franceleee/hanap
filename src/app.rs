use std::collections::{BTreeMap, HashMap, HashSet};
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
    default_column_specs, BgEvent, ColumnId, ColumnSpec, DriveConfig, DriveStats, DuplicateGroup,
    FileCategory, FileRecord, FlourishMode, GroupBy, SearchQuery, SortOrder, SqlQueryResult,
    ViewMode,
};
use crate::scanner::{scan_drive_in_background, start_live_watcher};
use crate::theme;
use crate::util::{
    extract_drive_label, format_bytes, format_duration, format_resolution, format_timestamp,
    group_label_for, install_windows_context_menu, is_windows_context_menu_installed,
    move_to_recycle_bin, open_file, remove_windows_context_menu, reveal_in_folder,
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

struct SearchTabState {
    id: usize,
    query: SearchQuery,
    results: Vec<FileRecord>,
    selected_file_id: Option<i64>,
    dirty: bool,
}

impl SearchTabState {
    fn new(id: usize, folder_filter: Option<String>) -> Self {
        let mut query = SearchQuery::default();
        query.folder_filter = folder_filter;
        Self {
            id,
            query,
            results: Vec::new(),
            selected_file_id: None,
            dirty: true,
        }
    }

    fn title(&self) -> String {
        if let Some(ref folder) = self.query.folder_filter {
            let trimmed = folder.trim().trim_end_matches(['\\', '/']);
            if let Some(last) = Path::new(trimmed).file_name().and_then(|s| s.to_str()) {
                return truncate_str(last, 20);
            }
            return truncate_str(folder, 20);
        }
        if !self.query.text.trim().is_empty() {
            return format!("\"{}\"", truncate_str(self.query.text.trim(), 16));
        }
        if let Some(ref drv) = self.query.drive_filter {
            return format!("Drive {}", drv);
        }
        if self.query.category != FileCategory::All {
            return self.query.category.label().to_string();
        }
        "All Files".to_string()
    }
}

enum ItemAction {
    Select(FileRecord),
    Open(FileRecord),
    OpenFolderInCurrentTab(String),
    OpenFolderInNewTab(String),
    RevealInExplorer(String),
    CopyText(String, &'static str),
    RefreshVideoFrame(FileRecord),
    Trash(String),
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

    // Multi-tab search state
    search_tabs: Vec<SearchTabState>,
    active_search_tab: usize,
    next_tab_id: usize,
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
    context_menu_installed: bool,

    // Background workers & live watcher
    bg_tx: Sender<BgEvent>,
    bg_rx: Receiver<BgEvent>,
    _watcher: Option<RecommendedWatcher>,
    video_batch_running: bool,
    video_batch_cancel: Arc<AtomicBool>,
    status_line: String,

    // Seasonal flourish
    flourish: SeasonalFlourish,

    // Windows "Choose Details" column editor modal
    show_choose_details: bool,
    choose_details_selected: usize,
}

impl HanapApp {
    pub fn new(cc: &eframe::CreationContext<'_>, initial_folder: Option<String>) -> Self {
        theme::configure_fonts(&cc.egui_ctx);

        let config = AppConfig::load();
        theme::apply_theme(&cc.egui_ctx, config.ui_font_size);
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
        let context_menu_installed = is_windows_context_menu_installed();

        let status_line = if let Some(ref f) = initial_folder {
            format!("Opened in folder: {}", f)
        } else {
            "Ready — open Drives & Settings to scan your drives.".to_string()
        };

        let first_tab = SearchTabState::new(1, initial_folder);

        let mut app = Self {
            config,
            db,
            active_tab: ActiveTab::Search,
            search_tabs: vec![first_tab],
            active_search_tab: 0,
            next_tab_id: 2,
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
            context_menu_installed,
            bg_tx,
            bg_rx,
            _watcher: watcher,
            video_batch_running: false,
            video_batch_cancel: Arc::new(AtomicBool::new(false)),
            status_line,
            flourish: SeasonalFlourish::new(),
            show_choose_details: false,
            choose_details_selected: 0,
        };

        app.refresh_stats();
        app.refresh_active_search();
        if let Some(ref db) = app.db {
            if let Ok(groups) = load_duplicate_groups(db, (app.config.duplicate_min_kb * 1024) as i64)
            {
                app.duplicate_groups = groups;
            }
        }
        app
    }

    fn open_new_search_tab(&mut self, folder_filter: Option<String>) {
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        let tab = SearchTabState::new(id, folder_filter);
        self.search_tabs.push(tab);
        self.active_search_tab = self.search_tabs.len() - 1;
        self.active_tab = ActiveTab::Search;
        self.focus_search_once = true;
        self.refresh_active_search();
    }

    fn close_search_tab(&mut self, idx: usize) {
        if self.search_tabs.len() <= 1 || idx >= self.search_tabs.len() {
            return;
        }
        self.search_tabs.remove(idx);
        if self.active_search_tab >= self.search_tabs.len() {
            self.active_search_tab = self.search_tabs.len() - 1;
        }
        self.refresh_active_search();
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

    fn mark_all_tabs_dirty(&mut self) {
        for t in &mut self.search_tabs {
            t.dirty = true;
        }
    }

    fn refresh_active_search(&mut self) {
        let idx = self.active_search_tab.min(self.search_tabs.len() - 1);
        if let Some(ref db) = self.db {
            match db.search(&self.search_tabs[idx].query) {
                Ok(rows) => {
                    self.search_tabs[idx].results = rows;
                }
                Err(e) => {
                    self.status_line = format!("Search error: {}", e);
                }
            }
        }
        self.search_tabs[idx].dirty = false;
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
            self.mark_all_tabs_dirty();
            self.refresh_active_search();
        }
    }

    fn get_or_load_texture(&mut self, ctx: &Context, image_path: &str) -> Option<TextureHandle> {
        if let Some(tex) = self.textures.get(image_path) {
            return Some(tex.clone());
        }
        if self.failed_textures.contains(image_path) {
            return None;
        }
        if self.textures.len() > 260 {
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
                self.mark_all_tabs_dirty();
                self.refresh_active_search();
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

    fn handle_item_actions(&mut self, ctx: &Context, actions: Vec<ItemAction>) {
        for action in actions {
            match action {
                ItemAction::Select(rec) => {
                    let tab = &mut self.search_tabs[self.active_search_tab];
                    tab.selected_file_id = Some(rec.id);
                    if rec.category == "video" && rec.thumb_path.is_none() {
                        self.request_video_probe(&rec);
                    }
                }
                ItemAction::Open(rec) => {
                    if rec.is_dir {
                        let tab = &mut self.search_tabs[self.active_search_tab];
                        tab.query.folder_filter = Some(rec.path);
                        tab.query.drive_filter = None;
                        tab.dirty = true;
                    } else if let Err(e) = open_file(&rec.path) {
                        self.status_line = e;
                    }
                }
                ItemAction::OpenFolderInCurrentTab(folder) => {
                    let tab = &mut self.search_tabs[self.active_search_tab];
                    tab.query.folder_filter = Some(folder);
                    tab.query.drive_filter = None;
                    tab.dirty = true;
                }
                ItemAction::OpenFolderInNewTab(folder) => {
                    self.open_new_search_tab(Some(folder));
                }
                ItemAction::RevealInExplorer(path) => {
                    if let Err(e) = reveal_in_folder(&path) {
                        self.status_line = e;
                    }
                }
                ItemAction::CopyText(text, label) => {
                    ctx.copy_text(text);
                    self.status_line = format!("Copied {} to clipboard.", label);
                }
                ItemAction::RefreshVideoFrame(rec) => {
                    if let Some(ref tp) = rec.thumb_path {
                        let _ = std::fs::remove_file(tp);
                        self.textures.remove(tp);
                        self.failed_textures.remove(tp);
                    }
                    self.request_video_probe(&rec);
                }
                ItemAction::Trash(path) => {
                    self.trash_and_forget(&path);
                }
            }
        }
    }

    fn toggle_sort_column(&mut self, field: ColumnId) {
        let tab = &mut self.search_tabs[self.active_search_tab];
        if tab.query.sort_field == field {
            tab.query.sort_order = tab.query.sort_order.toggle();
        } else {
            tab.query.sort_field = field;
            tab.query.sort_order = match field {
                ColumnId::Name
                | ColumnId::Drive
                | ColumnId::Category
                | ColumnId::Extension
                | ColumnId::FolderPath
                | ColumnId::FullPath => SortOrder::Asc,
                _ => SortOrder::Desc,
            };
        }
        tab.dirty = true;
    }
}

impl eframe::App for HanapApp {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        self.process_bg_events();

        if self.search_tabs[self.active_search_tab].dirty {
            self.refresh_active_search();
        }

        // Global app keyboard shortcuts (Windows Explorer style)
        if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::F)) {
            self.active_tab = ActiveTab::Search;
            self.focus_search_once = true;
        }
        if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::T)) {
            self.open_new_search_tab(None);
        }
        if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::W))
            && self.active_tab == ActiveTab::Search
            && self.search_tabs.len() > 1
        {
            let idx = self.active_search_tab;
            self.close_search_tab(idx);
        }
        if ctx.input(|i| i.modifiers.alt && i.key_pressed(egui::Key::P)) {
            self.config.show_preview_pane = !self.config.show_preview_pane;
            let _ = self.config.save();
        }
        if ctx.input(|i| i.key_pressed(egui::Key::F5)) && self.active_tab == ActiveTab::Search {
            self.refresh_active_search();
            self.status_line = "Refreshed search results.".to_string();
        }

        // Ctrl + Mouse Wheel zooms thumbnails just like Windows Explorer
        if self.active_tab == ActiveTab::Search {
            let zoom_delta = ctx.input(|i| {
                if i.modifiers.ctrl && i.raw_scroll_delta.y.abs() > 0.1 {
                    i.raw_scroll_delta.y
                } else {
                    0.0
                }
            });
            if zoom_delta != 0.0 {
                if !self.config.view_mode.is_icon_grid() && zoom_delta > 0.0 {
                    self.config.view_mode = ViewMode::MediumIcons;
                }
                let step = if zoom_delta > 0.0 { 0.1 } else { -0.1 };
                self.config.thumb_scale = (self.config.thumb_scale + step).clamp(0.55, 2.2);
                let _ = self.config.save();
            }
        }

        // Top Navigation Bar
        egui::TopBottomPanel::top("top_nav")
            .frame(
                egui::Frame::none()
                    .fill(theme::BG_PANEL)
                    .inner_margin(egui::Margin::symmetric(12.0, 8.0))
                    .stroke(egui::Stroke::new(1.0_f32, theme::BORDER_SUBTLE)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(theme::semibold("HANAP", 18.0).color(theme::ACCENT));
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
                                    ui.selectable_value(
                                        &mut self.config.flourish_mode,
                                        m,
                                        m.label(),
                                    );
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
                            .color(theme::TEXT_SECONDARY),
                        );
                    });
                });
            });

        // Bottom Status Bar
        egui::TopBottomPanel::bottom("bottom_status")
            .frame(
                egui::Frame::none()
                    .fill(theme::BG_PANEL)
                    .inner_margin(egui::Margin::symmetric(12.0, 5.0))
                    .stroke(egui::Stroke::new(1.0_f32, theme::BORDER_SUBTLE)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(&self.status_line)
                            .small()
                            .color(theme::TEXT_SECONDARY),
                    );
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

        // Windows Explorer-style "Choose Details" column editor dialog
        if self.show_choose_details {
            self.ui_choose_details_dialog(ctx);
        }
    }
}

impl HanapApp {
    fn ui_search_tab(&mut self, ctx: &Context) {
        // Keyboard arrow navigation, Enter, Delete, Alt+Up/Backspace, Ctrl+C inside Search tab
        let mut kb_actions: Vec<ItemAction> = Vec::new();
        let text_editing = ctx.wants_keyboard_input();
        let move_down = ctx.input(|i| i.key_pressed(egui::Key::ArrowDown));
        let move_up = ctx.input(|i| !i.modifiers.alt && i.key_pressed(egui::Key::ArrowUp));
        let press_enter = !text_editing && ctx.input(|i| i.key_pressed(egui::Key::Enter));
        let press_delete = !text_editing && ctx.input(|i| i.key_pressed(egui::Key::Delete));
        let press_copy = !text_editing
            && ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::C));
        let go_parent = !text_editing
            && ctx.input(|i| {
                (i.modifiers.alt && i.key_pressed(egui::Key::ArrowUp))
                    || i.key_pressed(egui::Key::Backspace)
            });

        if go_parent {
            let tab = &mut self.search_tabs[self.active_search_tab];
            if let Some(ref folder) = tab.query.folder_filter.clone() {
                let trimmed = folder.trim().trim_end_matches(['\\', '/']);
                let parent = Path::new(trimmed)
                    .parent()
                    .map(|p| p.to_string_lossy().to_string())
                    .filter(|s| !s.is_empty());
                tab.query.folder_filter = parent;
                tab.dirty = true;
            }
        }

        if move_down || move_up || press_enter || press_delete || press_copy {
            let tab = &self.search_tabs[self.active_search_tab];
            if !tab.results.is_empty() {
                let current_pos = tab
                    .selected_file_id
                    .and_then(|id| tab.results.iter().position(|r| r.id == id));

                if move_down {
                    let next = match current_pos {
                        Some(p) => (p + 1).min(tab.results.len() - 1),
                        None => 0,
                    };
                    kb_actions.push(ItemAction::Select(tab.results[next].clone()));
                } else if move_up {
                    let prev = match current_pos {
                        Some(p) => p.saturating_sub(1),
                        None => 0,
                    };
                    kb_actions.push(ItemAction::Select(tab.results[prev].clone()));
                } else if press_enter {
                    if let Some(pos) = current_pos {
                        kb_actions.push(ItemAction::Open(tab.results[pos].clone()));
                    }
                } else if press_delete {
                    if let Some(pos) = current_pos {
                        kb_actions.push(ItemAction::Trash(tab.results[pos].path.clone()));
                    }
                } else if press_copy {
                    if let Some(pos) = current_pos {
                        kb_actions.push(ItemAction::CopyText(
                            tab.results[pos].path.clone(),
                            "full path",
                        ));
                    }
                }
            }
        }
        if !kb_actions.is_empty() {
            self.handle_item_actions(ctx, kb_actions);
        }

        // Right Preview Side Panel (toggleable in ALL 6 view modes via Alt+P or toolbar)
        if self.config.show_preview_pane {
            egui::SidePanel::right("preview_panel")
                .resizable(true)
                .default_width(360.0)
                .min_width(250.0)
                .show(ctx, |ui| {
                    self.ui_preview_pane(ctx, ui);
                });
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            // 1. Multi-Tab Search Strip + Folder Breadcrumb
            let mut switch_to: Option<usize> = None;
            let mut close_idx: Option<usize> = None;
            let mut add_new_tab = false;

            ui.horizontal(|ui| {
                for (idx, tab) in self.search_tabs.iter().enumerate() {
                    let selected = idx == self.active_search_tab;
                    let (fill, stroke) = if selected {
                        (theme::BG_SELECTED, egui::Stroke::new(1.0_f32, theme::BORDER_ACTIVE))
                    } else {
                        (theme::BG_SURFACE, egui::Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
                    };
                    egui::Frame::none()
                        .fill(fill)
                        .stroke(stroke)
                        .rounding(6.0)
                        .inner_margin(egui::Margin::symmetric(10.0, 4.0))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                if ui
                                    .selectable_label(selected, tab.title())
                                    .clicked()
                                {
                                    switch_to = Some(idx);
                                }
                                if self.search_tabs.len() > 1 {
                                    if ui
                                        .small_button("×")
                                        .on_hover_text("Close tab (Ctrl+W)")
                                        .clicked()
                                    {
                                        close_idx = Some(idx);
                                    }
                                }
                            });
                        });
                }

                if ui
                    .small_button("➕")
                    .on_hover_text("New Search Tab (Ctrl+T)")
                    .clicked()
                {
                    add_new_tab = true;
                }

                // Active folder breadcrumb (if opened via "Open in Hanap")
                let folder_opt = self.search_tabs[self.active_search_tab]
                    .query
                    .folder_filter
                    .clone();
                if let Some(folder) = folder_opt {
                    ui.separator();
                    ui.label(
                        RichText::new(format!("📁 {}", folder))
                            .small()
                            .color(theme::ACCENT_SOFT),
                    );
                    if ui
                        .small_button("⬆ Up")
                        .on_hover_text("Go to parent folder")
                        .clicked()
                    {
                        let trimmed = folder.trim().trim_end_matches(['\\', '/']);
                        let parent = Path::new(trimmed)
                            .parent()
                            .map(|p| p.to_string_lossy().to_string())
                            .filter(|s| !s.is_empty());
                        let tab = &mut self.search_tabs[self.active_search_tab];
                        tab.query.folder_filter = parent;
                        tab.dirty = true;
                    }
                    if ui
                        .small_button("× Clear folder")
                        .clicked()
                    {
                        let tab = &mut self.search_tabs[self.active_search_tab];
                        tab.query.folder_filter = None;
                        tab.dirty = true;
                    }
                }
            });

            if let Some(i) = switch_to {
                self.active_search_tab = i;
                if self.search_tabs[i].dirty {
                    self.refresh_active_search();
                }
            }
            if let Some(i) = close_idx {
                self.close_search_tab(i);
            }
            if add_new_tab {
                self.open_new_search_tab(None);
            }

            ui.add_space(4.0);

            // 2. Search Input Row
            ui.horizontal(|ui| {
                let tab = &mut self.search_tabs[self.active_search_tab];
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut tab.query.text)
                        .hint_text("Search files, videos, or folders... (e.g. ext:mp4 size:>100mb -temp) (Ctrl+F)")
                        .margin(egui::Margin::symmetric(10.0, 6.0))
                        .desired_width((ui.available_width() - 155.0).max(180.0)),
                );
                if self.focus_search_once {
                    resp.request_focus();
                    self.focus_search_once = false;
                }
                if resp.changed() {
                    tab.dirty = true;
                }
                if ui.button("Clear").clicked() && !tab.query.text.is_empty() {
                    tab.query.text.clear();
                    tab.dirty = true;
                }
                ui.label(
                    RichText::new(format!("{} items", tab.results.len()))
                        .small()
                        .color(theme::TEXT_SECONDARY),
                );
            });

            ui.add_space(4.0);

            // 3. Category & Drive Filters Row
            ui.horizontal_wrapped(|ui| {
                let tab = &mut self.search_tabs[self.active_search_tab];
                for cat in FileCategory::ALL_FILTERS {
                    if ui
                        .selectable_label(tab.query.category == cat, cat.label())
                        .clicked()
                    {
                        tab.query.category = cat;
                        tab.dirty = true;
                    }
                }

                ui.separator();

                if ui
                    .selectable_label(tab.query.drive_filter.is_none(), "All Drives")
                    .clicked()
                {
                    tab.query.drive_filter = None;
                    tab.dirty = true;
                }

                let drive_codes: Vec<(String, bool)> = self
                    .config
                    .drives
                    .iter()
                    .map(|d| (extract_drive_label(Path::new(&d.root_path)), d.is_archive))
                    .collect();

                for (code, is_archive) in drive_codes {
                    let selected = tab.query.drive_filter.as_deref() == Some(code.as_str());
                    let label = if is_archive {
                        format!("{} (Arch)", code)
                    } else {
                        code.clone()
                    };
                    if ui.selectable_label(selected, label).clicked() {
                        tab.query.drive_filter = Some(code);
                        tab.dirty = true;
                    }
                }
            });

            ui.add_space(4.0);

            // 4. Windows Explorer-Style View Controls Row
            let mut config_changed = false;
            ui.horizontal_wrapped(|ui| {
                // View Mode selector (6 classic Windows Explorer views)
                let prev_view = self.config.view_mode;
                egui::ComboBox::from_label("View")
                    .selected_text(self.config.view_mode.label())
                    .show_ui(ui, |ui| {
                        for vm in ViewMode::ALL {
                            ui.selectable_value(&mut self.config.view_mode, vm, vm.label());
                        }
                    });
                if self.config.view_mode != prev_view {
                    config_changed = true;
                }

                // Live thumbnail size slider for icon views
                if self.config.view_mode.is_icon_grid() {
                    let resp = ui.add(
                        egui::Slider::new(&mut self.config.thumb_scale, 0.55..=2.2)
                            .show_value(false)
                            .text("Zoom"),
                    );
                    if resp.changed() {
                        config_changed = true;
                    }
                }

                // Toggleable Columns menu in Details view (plus Windows "Choose Details..." dialog)
                let mut autofit_all_toolbar = false;
                if self.config.view_mode == ViewMode::Details {
                    ui.menu_button("Columns ▾", |ui| {
                        for col in &mut self.config.column_specs {
                            if col.id == ColumnId::Name {
                                continue;
                            }
                            if ui.checkbox(&mut col.visible, col.id.label()).changed() {
                                config_changed = true;
                            }
                        }
                        ui.separator();
                        if ui.button("↔ Size All Columns to Fit").clicked() {
                            autofit_all_toolbar = true;
                            ui.close_menu();
                        }
                        if ui.button("⚙ More… (Choose Details)").clicked() {
                            self.show_choose_details = true;
                            ui.close_menu();
                        }
                        if ui.button("↺ Reset Columns").clicked() {
                            self.config.column_specs = default_column_specs();
                            config_changed = true;
                            ui.close_menu();
                        }
                    });
                }
                if autofit_all_toolbar {
                    let results = &self.search_tabs[self.active_search_tab].results;
                    for col in &mut self.config.column_specs {
                        if col.visible {
                            col.width = autofit_column_width(ui, col.id, results);
                        }
                    }
                    config_changed = true;
                }

                ui.separator();

                // Group By selector
                let prev_group = self.config.group_by;
                egui::ComboBox::from_label("Group")
                    .selected_text(self.config.group_by.label())
                    .show_ui(ui, |ui| {
                        for gb in GroupBy::ALL {
                            ui.selectable_value(&mut self.config.group_by, gb, gb.label());
                        }
                    });
                if self.config.group_by != prev_group {
                    config_changed = true;
                }

                ui.separator();

                // Sort selector (every Windows column is sortable)
                let tab = &mut self.search_tabs[self.active_search_tab];
                let prev_sort = tab.query.sort_field;
                egui::ComboBox::from_label("Sort")
                    .selected_text(tab.query.sort_field.label())
                    .show_ui(ui, |ui| {
                        for sf in ColumnId::ALL {
                            ui.selectable_value(&mut tab.query.sort_field, sf, sf.label());
                        }
                    });
                if tab.query.sort_field != prev_sort {
                    tab.dirty = true;
                }
                if ui.button(tab.query.sort_order.arrow()).clicked() {
                    tab.query.sort_order = tab.query.sort_order.toggle();
                    tab.dirty = true;
                }

                ui.separator();

                // Preview Pane toggle (Alt+P)
                if ui
                    .selectable_label(self.config.show_preview_pane, "◫ Preview (Alt+P)")
                    .clicked()
                {
                    self.config.show_preview_pane = !self.config.show_preview_pane;
                    config_changed = true;
                }
            });

            if config_changed {
                let _ = self.config.save();
            }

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

            if self.search_tabs[self.active_search_tab].results.is_empty() {
                ui.vertical_centered(|ui| {
                    ui.add_space(40.0);
                    ui.label("No matching files found.");
                });
                return;
            }

            // Dispatch to the active Windows view mode
            match self.config.view_mode {
                ViewMode::Details => self.ui_details_view(ctx, ui),
                ViewMode::List => self.ui_compact_list_view(ctx, ui),
                ViewMode::ExtraLargeIcons
                | ViewMode::LargeIcons
                | ViewMode::MediumIcons
                | ViewMode::SmallIcons => self.ui_icon_grid_view(ctx, ui),
            }
        });
    }

    fn ui_details_view(&mut self, ctx: &Context, ui: &mut egui::Ui) {
        let sort_field = self.search_tabs[self.active_search_tab].query.sort_field;
        let sort_arrow = self.search_tabs[self.active_search_tab].query.sort_order.arrow();

        // Clickable, drag-resizable, right-clickable Windows-style column headers
        let mut clicked_sort: Option<ColumnId> = None;
        let mut save_columns = false;
        let mut open_choose_details = false;
        let mut toggle_col_id: Option<ColumnId> = None;
        let mut autofit_col: Option<ColumnId> = None;
        let mut autofit_all = !ctx.wants_keyboard_input()
            && ctx.input(|i| {
                i.modifiers.command
                    && (i.key_pressed(egui::Key::Plus) || i.key_pressed(egui::Key::Equals))
            });

        // Snapshot column list for right-click context menus on headers
        let menu_snapshot: Vec<(ColumnId, bool)> = self
            .config
            .column_specs
            .iter()
            .map(|c| (c.id, c.visible))
            .collect();

        let mut actions: Vec<ItemAction> = Vec::new();
        let selected_id = self.search_tabs[self.active_search_tab].selected_file_id;
        let row_height = (self.config.ui_font_size * 2.0).max(28.0);
        let header_height = 30.0;
        let header_font_size = (self.config.ui_font_size - 1.5).max(12.0);
        let row_font_size = self.config.ui_font_size;

        egui::Frame::none()
            .fill(theme::BG_BASE)
            .stroke(egui::Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
            .rounding(6.0)
            .inner_margin(egui::Margin::same(1.0))
            .show(ui, |ui| {
                ui.push_id("details_h_scroll", |ui| {
                    egui::ScrollArea::horizontal()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            let header_resp = egui::Frame::none()
                                .fill(theme::BG_SURFACE)
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 0.0;
                                        for col in &mut self.config.column_specs {
                                            if !col.visible {
                                                continue;
                                            }
                                            let is_sorted = sort_field == col.id;
                                            let title = if is_sorted {
                                                format!("{} {}", col.id.label(), sort_arrow)
                                            } else {
                                                col.id.label().to_string()
                                            };
                                            let resp = details_header_cell(
                                                ui,
                                                col.width,
                                                header_height,
                                                &title,
                                                is_sorted,
                                                header_font_size,
                                            );
                                            if resp.clicked() {
                                                clicked_sort = Some(col.id);
                                            }
                                            resp.context_menu(|ui| {
                                                if ui.button("↔ Size Column to Fit").clicked() {
                                                    autofit_col = Some(col.id);
                                                    ui.close_menu();
                                                }
                                                if ui.button("↔ Size All Columns to Fit").clicked() {
                                                    autofit_all = true;
                                                    ui.close_menu();
                                                }
                                                ui.separator();
                                                ui.label(RichText::new("Columns").strong());
                                                for &(cid, is_vis) in &menu_snapshot {
                                                    if cid == ColumnId::Name {
                                                        continue;
                                                    }
                                                    let mut checked = is_vis;
                                                    if ui.checkbox(&mut checked, cid.label()).changed() {
                                                        toggle_col_id = Some(cid);
                                                        ui.close_menu();
                                                    }
                                                }
                                                ui.separator();
                                                if ui.button("⚙ More… (Choose Details)").clicked() {
                                                    open_choose_details = true;
                                                    ui.close_menu();
                                                }
                                            });

                                            let (drag_stopped, dbl_clicked) = column_resizer(
                                                ui,
                                                &mut col.width,
                                                header_height,
                                                col.id.min_width(),
                                                col.id.max_width(),
                                            );
                                            if drag_stopped {
                                                save_columns = true;
                                            }
                                            if dbl_clicked {
                                                autofit_col = Some(col.id);
                                            }
                                        }
                                    });
                                })
                                .response;

                            ui.painter().hline(
                                header_resp.rect.x_range(),
                                header_resp.rect.bottom(),
                                egui::Stroke::new(1.0_f32, theme::BORDER_SUBTLE),
                            );

                            if let Some(cid) = autofit_col {
                                let results = &self.search_tabs[self.active_search_tab].results;
                                if let Some(c) =
                                    self.config.column_specs.iter_mut().find(|c| c.id == cid)
                                {
                                    c.width = autofit_column_width(ui, cid, results);
                                    save_columns = true;
                                }
                            }
                            if autofit_all {
                                let results = &self.search_tabs[self.active_search_tab].results;
                                for c in &mut self.config.column_specs {
                                    if c.visible {
                                        c.width = autofit_column_width(ui, c.id, results);
                                    }
                                }
                                save_columns = true;
                            }
                            if let Some(cid) = toggle_col_id {
                                if let Some(c) =
                                    self.config.column_specs.iter_mut().find(|c| c.id == cid)
                                {
                                    c.visible = !c.visible;
                                    save_columns = true;
                                }
                            }
                            if open_choose_details {
                                self.show_choose_details = true;
                            }
                            if save_columns {
                                let _ = self.config.save();
                            }
                            if let Some(sf) = clicked_sort {
                                self.toggle_sort_column(sf);
                            }

                            let visible_cols: Vec<ColumnSpec> = self
                                .config
                                .column_specs
                                .iter()
                                .filter(|c| c.visible)
                                .cloned()
                                .collect();

                            if self.config.group_by == GroupBy::None {
                                let total_rows =
                                    self.search_tabs[self.active_search_tab].results.len();
                                ui.push_id("details_flat_scroll", |ui| {
                                    egui::ScrollArea::vertical()
                                        .auto_shrink([false, false])
                                        .show_rows(ui, row_height, total_rows, |ui, row_range| {
                                            ui.spacing_mut().item_spacing.y = 0.0;
                                            for idx in row_range {
                                                let rec = &self.search_tabs[self.active_search_tab]
                                                    .results[idx];
                                                render_details_row(
                                                    ui,
                                                    rec,
                                                    selected_id == Some(rec.id),
                                                    0.0,
                                                    row_height,
                                                    row_font_size,
                                                    &visible_cols,
                                                    &mut actions,
                                                );
                                            }
                                        });
                                });
                            } else {
                                let groups = group_results(
                                    &self.search_tabs[self.active_search_tab].results,
                                    self.config.group_by,
                                );
                                ui.push_id("details_grouped_scroll", |ui| {
                                    egui::ScrollArea::vertical()
                                        .auto_shrink([false, false])
                                        .show(ui, |ui| {
                                            ui.spacing_mut().item_spacing.y = 0.0;
                                            for (group_name, indices) in groups {
                                                let header =
                                                    format!("{} ({})", group_name, indices.len());
                                                egui::CollapsingHeader::new(
                                                    RichText::new(header).strong(),
                                                )
                                                .default_open(true)
                                                .show(ui, |ui| {
                                                    for idx in indices {
                                                        let rec = &self.search_tabs
                                                            [self.active_search_tab]
                                                            .results[idx];
                                                        render_details_row(
                                                            ui,
                                                            rec,
                                                            selected_id == Some(rec.id),
                                                            18.0,
                                                            row_height,
                                                            row_font_size,
                                                            &visible_cols,
                                                            &mut actions,
                                                        );
                                                    }
                                                });
                                            }
                                        });
                                });
                            }
                        });
                });
            });

        if !actions.is_empty() {
            self.handle_item_actions(ctx, actions);
        }
    }

    fn ui_choose_details_dialog(&mut self, ctx: &Context) {
        let mut open = self.show_choose_details;
        let mut close_clicked = false;
        let mut changed = false;

        egui::Window::new("Choose Details")
            .open(&mut open)
            .resizable(true)
            .default_width(440.0)
            .default_height(460.0)
            .show(ctx, |ui| {
                ui.label("Select the details you want to display in Details view, reorder them, or set exact pixel widths:");
                ui.add_space(6.0);

                ui.horizontal(|ui| {
                    // Left: ordered column list with checkboxes
                    ui.vertical(|ui| {
                        ui.set_width(275.0);
                        ui.push_id("choose_details_list", |ui| {
                            egui::ScrollArea::vertical()
                                .max_height(310.0)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    for (idx, col) in self.config.column_specs.iter_mut().enumerate()
                                    {
                                        let selected = self.choose_details_selected == idx;
                                        ui.horizontal(|ui| {
                                            let is_name = col.id == ColumnId::Name;
                                            let cb = ui.add_enabled(
                                                !is_name,
                                                egui::Checkbox::new(&mut col.visible, ""),
                                            );
                                            if cb.changed() {
                                                changed = true;
                                            }
                                            if ui
                                                .selectable_label(selected, col.id.label())
                                                .clicked()
                                            {
                                                self.choose_details_selected = idx;
                                            }
                                        });
                                    }
                                });
                        });
                    });

                    ui.separator();

                    // Right: Windows Explorer-style action buttons (Move Up / Move Down / Show / Hide)
                    ui.vertical(|ui| {
                        let len = self.config.column_specs.len();
                        let sel = self.choose_details_selected.min(len.saturating_sub(1));

                        if ui
                            .add_enabled(sel > 0, egui::Button::new("⬆ Move Up").min_size(Vec2::new(115.0, 26.0)))
                            .clicked()
                        {
                            self.config.column_specs.swap(sel, sel - 1);
                            self.choose_details_selected = sel - 1;
                            changed = true;
                        }
                        if ui
                            .add_enabled(
                                sel + 1 < len,
                                egui::Button::new("⬇ Move Down").min_size(Vec2::new(115.0, 26.0)),
                            )
                            .clicked()
                        {
                            self.config.column_specs.swap(sel, sel + 1);
                            self.choose_details_selected = sel + 1;
                            changed = true;
                        }
                        ui.add_space(8.0);
                        if let Some(col) = self.config.column_specs.get_mut(sel) {
                            let is_name = col.id == ColumnId::Name;
                            if ui
                                .add_enabled(
                                    !col.visible,
                                    egui::Button::new("Show").min_size(Vec2::new(115.0, 26.0)),
                                )
                                .clicked()
                            {
                                col.visible = true;
                                changed = true;
                            }
                            if ui
                                .add_enabled(
                                    col.visible && !is_name,
                                    egui::Button::new("Hide").min_size(Vec2::new(115.0, 26.0)),
                                )
                                .clicked()
                            {
                                col.visible = false;
                                changed = true;
                            }
                        }
                        ui.add_space(12.0);
                        if ui
                            .add(egui::Button::new("↺ Reset Defaults").min_size(Vec2::new(115.0, 26.0)))
                            .clicked()
                        {
                            self.config.column_specs = default_column_specs();
                            self.choose_details_selected = 0;
                            changed = true;
                        }
                    });
                });

                ui.separator();
                if let Some(col) = self.config.column_specs.get_mut(self.choose_details_selected) {
                    ui.horizontal(|ui| {
                        ui.label(format!("Width of '{}' (pixels):", col.id.label()));
                        let min_w = col.id.min_width();
                        let max_w = col.id.max_width();
                        if ui
                            .add(egui::DragValue::new(&mut col.width).range(min_w..=max_w).speed(2.0))
                            .changed()
                        {
                            changed = true;
                        }
                    });
                }

                ui.add_space(6.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("OK").clicked() {
                        close_clicked = true;
                    }
                });
            });

        if close_clicked {
            open = false;
        }
        if changed {
            let _ = self.config.save();
        }
        self.show_choose_details = open;
    }

    fn ui_compact_list_view(&mut self, ctx: &Context, ui: &mut egui::Ui) {
        let mut actions: Vec<ItemAction> = Vec::new();
        let selected_id = self.search_tabs[self.active_search_tab].selected_file_id;
        let row_height = (self.config.ui_font_size * 1.9).max(26.0);
        let col_w = 290.0;
        let cols = ((ui.available_width() / col_w).floor() as usize).max(1);
        let total_items = self.search_tabs[self.active_search_tab].results.len();
        let total_rows = (total_items + cols - 1) / cols;

        ui.push_id("compact_list_scroll", |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show_rows(ui, row_height, total_rows, |ui, row_range| {
                    for row_idx in row_range {
                        ui.horizontal(|ui| {
                            for col_idx in 0..cols {
                                let idx = row_idx * cols + col_idx;
                                if idx >= total_items {
                                    break;
                                }
                                let rec = &self.search_tabs[self.active_search_tab].results[idx];
                                let is_sel = selected_id == Some(rec.id);
                                let label =
                                    format!("{} {}", category_icon(&rec.category), &rec.name);
                                let resp = paint_aligned_cell(
                                    ui,
                                    Vec2::new(col_w - 6.0, row_height),
                                    label,
                                    if is_sel {
                                        Some(theme::BG_SELECTED)
                                    } else {
                                        None
                                    },
                                    Some(theme::BG_HOVER),
                                )
                                .on_hover_text(&rec.path);
                                if resp.clicked() {
                                    actions.push(ItemAction::Select(rec.clone()));
                                }
                                if resp.double_clicked() {
                                    actions.push(ItemAction::Open(rec.clone()));
                                }
                                attach_item_context_menu(&resp, rec, &mut actions);
                            }
                        });
                    }
                });
        });

        if !actions.is_empty() {
            self.handle_item_actions(ctx, actions);
        }
    }

    fn ui_icon_grid_view(&mut self, ctx: &Context, ui: &mut egui::Ui) {
        let (base_w, base_h, base_thumb_h) = self.config.view_mode.base_card_dims();
        let scale = self.config.thumb_scale.clamp(0.55, 2.2);
        let card_w = (base_w * scale).clamp(105.0, 520.0);
        let card_h = (base_h * scale).clamp(96.0, 420.0);
        let thumb_h = (base_thumb_h * scale).clamp(48.0, 320.0);
        let spacing = 8.0;
        let cols = ((ui.available_width() / (card_w + spacing)).floor() as usize).max(1);

        let mut actions: Vec<ItemAction> = Vec::new();
        let mut probe_queue: Vec<FileRecord> = Vec::new();
        let selected_id = self.search_tabs[self.active_search_tab].selected_file_id;

        if self.config.group_by == GroupBy::None {
            let total_items = self.search_tabs[self.active_search_tab].results.len();
            let total_rows = (total_items + cols - 1) / cols;

            ui.push_id("icon_grid_flat", |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show_rows(ui, card_h + spacing, total_rows, |ui, row_range| {
                        for row_idx in row_range {
                            ui.horizontal(|ui| {
                                for col_idx in 0..cols {
                                    let idx = row_idx * cols + col_idx;
                                    if idx >= total_items {
                                        break;
                                    }
                                    let rec =
                                        self.search_tabs[self.active_search_tab].results[idx].clone();
                                    self.render_icon_card(
                                        ctx,
                                        ui,
                                        &rec,
                                        selected_id == Some(rec.id),
                                        card_w,
                                        card_h,
                                        thumb_h,
                                        &mut probe_queue,
                                        &mut actions,
                                    );
                                }
                            });
                            ui.add_space(4.0);
                        }
                    });
            });
        } else {
            let groups = group_results(
                &self.search_tabs[self.active_search_tab].results,
                self.config.group_by,
            );
            ui.push_id("icon_grid_grouped", |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for (group_name, indices) in groups {
                            let header = format!("{} ({})", group_name, indices.len());
                            egui::CollapsingHeader::new(RichText::new(header).strong())
                                .default_open(true)
                                .show(ui, |ui| {
                                    for chunk in indices.chunks(cols) {
                                        ui.horizontal(|ui| {
                                            for &idx in chunk {
                                                let rec = self.search_tabs[self.active_search_tab]
                                                    .results[idx]
                                                    .clone();
                                                self.render_icon_card(
                                                    ctx,
                                                    ui,
                                                    &rec,
                                                    selected_id == Some(rec.id),
                                                    card_w,
                                                    card_h,
                                                    thumb_h,
                                                    &mut probe_queue,
                                                    &mut actions,
                                                );
                                            }
                                        });
                                        ui.add_space(4.0);
                                    }
                                });
                        }
                    });
            });
        }

        for file in probe_queue {
            self.request_video_probe(&file);
        }
        if !actions.is_empty() {
            self.handle_item_actions(ctx, actions);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_icon_card(
        &mut self,
        ctx: &Context,
        ui: &mut egui::Ui,
        rec: &FileRecord,
        is_selected: bool,
        card_w: f32,
        card_h: f32,
        thumb_h: f32,
        probe_queue: &mut Vec<FileRecord>,
        actions: &mut Vec<ItemAction>,
    ) {
        let (frame_fill, frame_stroke) = if is_selected {
            (theme::BG_SELECTED, egui::Stroke::new(1.0_f32, theme::ACCENT))
        } else {
            (theme::BG_SURFACE, egui::Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
        };

        let card_resp = egui::Frame::none()
            .fill(frame_fill)
            .stroke(frame_stroke)
            .rounding(8.0)
            .inner_margin(8.0)
            .show(ui, |ui| {
                ui.set_width(card_w - 16.0);
                ui.set_height(card_h - 16.0);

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

                let thumb_size = Vec2::new(card_w - 16.0, thumb_h);
                if let Some(p) = preview_path {
                    if let Some(tex) = self.get_or_load_texture(ctx, &p) {
                        let img_size = fit_aspect(tex.size_vec2(), thumb_size);
                        ui.allocate_ui(thumb_size, |ui| {
                            ui.centered_and_justified(|ui| {
                                let resp = ui.add(
                                    egui::Image::new(egui::load::SizedTexture::new(
                                        tex.id(),
                                        img_size,
                                    ))
                                    .sense(egui::Sense::click()),
                                );
                                if resp.clicked() {
                                    actions.push(ItemAction::Select(rec.clone()));
                                }
                                if resp.double_clicked() {
                                    actions.push(ItemAction::Open(rec.clone()));
                                }
                                attach_item_context_menu(&resp, rec, actions);
                            });
                        });
                    } else {
                        ui.allocate_ui(thumb_size, |ui| {
                            ui.centered_and_justified(|ui| {
                                ui.label(RichText::new("Loading...").small().color(theme::TEXT_MUTED));
                            });
                        });
                    }
                } else {
                    ui.allocate_ui(thumb_size, |ui| {
                        ui.centered_and_justified(|ui| {
                            let placeholder = format!(
                                "{} {}",
                                category_icon(&rec.category),
                                rec.category
                            );
                            let resp = ui.button(placeholder);
                            if resp.clicked() {
                                actions.push(ItemAction::Select(rec.clone()));
                            }
                            if resp.double_clicked() {
                                actions.push(ItemAction::Open(rec.clone()));
                            }
                            attach_item_context_menu(&resp, rec, actions);
                        });
                    });
                }

                ui.add_space(3.0);
                let max_chars = ((card_w / 7.5) as usize).max(12);
                let name_resp = ui
                    .add(
                        egui::Label::new(RichText::new(truncate_str(&rec.name, max_chars)).strong().small())
                            .sense(egui::Sense::click()),
                    )
                    .on_hover_text(&rec.path);
                if name_resp.clicked() {
                    actions.push(ItemAction::Select(rec.clone()));
                }
                if name_resp.double_clicked() {
                    actions.push(ItemAction::Open(rec.clone()));
                }
                attach_item_context_menu(&name_resp, rec, actions);

                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("{} • {}", rec.drive, format_bytes(rec.size_bytes)))
                            .small()
                            .color(theme::TEXT_SECONDARY),
                    );
                    if rec.duration_sec.is_some() {
                        ui.label(
                            RichText::new(format_duration(rec.duration_sec))
                                .small()
                                .color(theme::ACCENT_SOFT),
                        );
                    }
                });
            })
            .response;

        attach_item_context_menu(&card_resp, rec, actions);
    }

    fn ui_preview_pane(&mut self, ctx: &Context, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading("Preview");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("×").on_hover_text("Hide Preview Pane (Alt+P)").clicked() {
                    self.config.show_preview_pane = false;
                    let _ = self.config.save();
                }
            });
        });
        ui.separator();

        let tab = &self.search_tabs[self.active_search_tab];
        let selected = tab
            .selected_file_id
            .and_then(|id| tab.results.iter().find(|r| r.id == id).cloned());

        let Some(rec) = selected else {
            ui.add_space(30.0);
            ui.label(
                RichText::new(
                    "Click any file or video (or use ↑/↓ arrow keys) to see its preview frame and details.",
                )
                .color(theme::TEXT_MUTED),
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
        let max_size = Vec2::new(box_w, 230.0);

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
                    theme::WARNING,
                    "FFmpeg not found — set FFmpeg path in Drives & Settings to enable video frames.",
                );
            } else if ui.button("Grab Preview Frame Now").clicked() {
                self.request_video_probe(&rec);
            }
        } else {
            ui.label(
                RichText::new(format!("No visual preview for {} files.", rec.category))
                    .color(theme::TEXT_MUTED),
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
        ui.label(RichText::new(&rec.parent_dir).small().color(theme::TEXT_SECONDARY));

        ui.add_space(10.0);
        let mut actions: Vec<ItemAction> = Vec::new();
        ui.horizontal_wrapped(|ui| {
            if ui.button("▶ Open").clicked() {
                actions.push(ItemAction::Open(rec.clone()));
            }
            if ui.button("📂 Explorer").clicked() {
                actions.push(ItemAction::RevealInExplorer(rec.path.clone()));
            }
            if rec.is_dir {
                if ui.button("➕ New Tab").clicked() {
                    actions.push(ItemAction::OpenFolderInNewTab(rec.path.clone()));
                }
            } else if ui.button("➕ Folder in Tab").clicked() {
                actions.push(ItemAction::OpenFolderInNewTab(rec.parent_dir.clone()));
            }
            if rec.category == "video" && ui.button("🔄 Refresh Frame").clicked() {
                actions.push(ItemAction::RefreshVideoFrame(rec.clone()));
            }
        });

        ui.add_space(8.0);
        if ui
            .button(RichText::new("🗑 Move to Recycle Bin").color(theme::DANGER))
            .clicked()
        {
            actions.push(ItemAction::Trash(rec.path.clone()));
        }

        if !actions.is_empty() {
            self.handle_item_actions(ctx, actions);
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
                    ui.label(RichText::new(&self.dup_progress_text).color(theme::WARNING));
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
                .color(theme::TEXT_SECONDARY),
            );
            ui.separator();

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
                                .fill(theme::BG_SURFACE)
                                .stroke(egui::Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
                                .rounding(8.0)
                                .inner_margin(10.0)
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(&file.drive)
                                                .strong()
                                                .color(theme::ACCENT_SOFT),
                                        );
                                        ui.label(RichText::new(&file.name).strong());
                                        if file.duration_sec.is_some() {
                                            ui.label(format_duration(file.duration_sec));
                                        }
                                    });
                                    ui.label(
                                        RichText::new(&file.path)
                                            .small()
                                            .color(theme::TEXT_SECONDARY),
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
                                                    .color(theme::DANGER),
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
                        .color(theme::TEXT_SECONDARY),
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
                    ui.label(RichText::new(q.description).small().color(theme::TEXT_MUTED));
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
                        .color(theme::SUCCESS),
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
                        .color(theme::TEXT_SECONDARY),
                    );
                }
            });

            ui.separator();

            if let Some(ref err) = self.sql_error {
                ui.colored_label(theme::DANGER, err);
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
                                .striped(false)
                                .spacing([16.0, 6.0])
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
                        .color(theme::TEXT_SECONDARY),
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
                        .striped(false)
                        .spacing([16.0, 6.0])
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
                    ui.heading("Appearance — Text Size");
                    ui.label(
                        RichText::new(
                            "Adjust the base font size across file lists, menus, and panels.",
                        )
                        .small()
                        .color(theme::TEXT_SECONDARY),
                    );
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        for (label, size) in [
                            ("Compact (13.5)", 13.5_f32),
                            ("Standard (15.0)", 15.0_f32),
                            ("Large (16.5)", 16.5_f32),
                        ] {
                            let selected = (self.config.ui_font_size - size).abs() < 0.25;
                            if ui.selectable_label(selected, label).clicked() {
                                self.config.ui_font_size = size;
                                theme::apply_theme(ctx, size);
                                let _ = self.config.save();
                            }
                        }
                    });

                    ui.add_space(16.0);
                    ui.separator();
                    ui.heading("Windows 10 Explorer Integration ('Open in Hanap')");
                    ui.label(
                        RichText::new(
                            "Adds 'Open in Hanap' when you right-click any folder, drive, or folder background in Windows Explorer (no admin rights needed).",
                        )
                        .small()
                        .color(theme::TEXT_SECONDARY),
                    );
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if self.context_menu_installed {
                            ui.colored_label(
                                theme::SUCCESS,
                                "✔ 'Open in Hanap' is installed in Windows right-click menu",
                            );
                            if ui.button("Remove from Right-Click Menu").clicked() {
                                match remove_windows_context_menu() {
                                    Ok(msg) => {
                                        self.context_menu_installed = false;
                                        self.status_line = msg;
                                    }
                                    Err(e) => self.status_line = e,
                                }
                            }
                        } else {
                            ui.label("Not installed yet.");
                            if ui.button("➕ Add 'Open in Hanap' to Windows Right-Click Menu").clicked() {
                                match install_windows_context_menu() {
                                    Ok(msg) => {
                                        self.context_menu_installed = true;
                                        self.status_line = msg;
                                    }
                                    Err(e) => self.status_line = e,
                                }
                            }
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
                                theme::SUCCESS
                            } else {
                                theme::WARNING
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
                        self.mark_all_tabs_dirty();
                        self.refresh_active_search();
                        self.status_line = "Settings saved.".to_string();
                    }
                });
            });
        });
    }
}

fn column_resizer(
    ui: &mut egui::Ui,
    width: &mut f32,
    height: f32,
    min_w: f32,
    max_w: f32,
) -> (bool, bool) {
    let (rect, resp) =
        ui.allocate_exact_size(Vec2::new(8.0, height), egui::Sense::click_and_drag());
    let resp = resp.on_hover_text("Drag to resize column • Double-click to auto-fit");
    let hovered = resp.hovered() || resp.dragged();
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    let color = if hovered {
        theme::ACCENT
    } else {
        theme::BORDER_SUBTLE
    };
    ui.painter().line_segment(
        [
            egui::pos2(rect.center().x, rect.top() + 5.0),
            egui::pos2(rect.center().x, rect.bottom() - 5.0),
        ],
        egui::Stroke::new(if hovered { 2.0_f32 } else { 1.0_f32 }, color),
    );
    if resp.dragged() {
        *width = (*width + resp.drag_delta().x).clamp(min_w, max_w);
    }
    (resp.drag_stopped(), resp.double_clicked())
}

fn autofit_column_width(ui: &egui::Ui, col_id: ColumnId, results: &[FileRecord]) -> f32 {
    let mut max_w = egui::WidgetText::from(RichText::new(col_id.label()).strong())
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::TextStyle::Body,
        )
        .size()
        .x
        + 32.0;
    for rec in results.iter().take(400) {
        let text = if col_id == ColumnId::Name {
            format!("{} {}", category_icon(&rec.category), &rec.name)
        } else {
            format_column_cell(rec, col_id, 512)
        };
        let w = egui::WidgetText::from(text)
            .into_galley(
                ui,
                Some(egui::TextWrapMode::Extend),
                f32::INFINITY,
                egui::TextStyle::Body,
            )
            .size()
            .x
            + 24.0;
        if w > max_w {
            max_w = w;
        }
    }
    max_w.clamp(col_id.min_width(), col_id.max_width())
}

/// Allocates a fixed-size clickable cell and paints left-aligned text without disturbing egui's layout cursor.
fn paint_aligned_cell(
    ui: &mut egui::Ui,
    size: Vec2,
    text: impl Into<egui::WidgetText>,
    base_fill: Option<Color32>,
    hover_fill: Option<Color32>,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    if ui.is_rect_visible(rect) {
        if let Some(fill) = base_fill {
            ui.painter().rect_filled(rect, 4.0, fill);
        } else if resp.hovered() {
            if let Some(fill) = hover_fill {
                ui.painter().rect_filled(rect, 4.0, fill);
            }
        }
        let text_rect = egui::Rect::from_min_max(
            egui::pos2(rect.left() + 8.0, rect.top()),
            egui::pos2((rect.right() - 6.0).max(rect.left() + 8.0), rect.bottom()),
        );
        let widget_text: egui::WidgetText = text.into();
        let galley = widget_text.into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            text_rect.width().max(1.0),
            egui::TextStyle::Body,
        );
        let pos = egui::pos2(text_rect.left(), rect.center().y - galley.size().y * 0.5);
        ui.painter()
            .with_clip_rect(text_rect.intersect(ui.clip_rect()))
            .galley(pos, galley, ui.visuals().text_color());
    }
    resp
}

fn details_header_cell(
    ui: &mut egui::Ui,
    width: f32,
    height: f32,
    title: &str,
    is_sorted: bool,
    font_size: f32,
) -> egui::Response {
    let color = if is_sorted {
        theme::ACCENT_SOFT
    } else {
        theme::TEXT_SECONDARY
    };
    paint_aligned_cell(
        ui,
        Vec2::new(width, height),
        theme::semibold(title, font_size).color(color),
        None,
        Some(theme::BG_ELEVATED),
    )
}

#[allow(clippy::too_many_arguments)]
fn render_details_row(
    ui: &mut egui::Ui,
    rec: &FileRecord,
    is_selected: bool,
    indent_offset: f32,
    row_height: f32,
    font_size: f32,
    visible_cols: &[ColumnSpec],
    actions: &mut Vec<ItemAction>,
) {
    let total_w: f32 = visible_cols
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let cw = if i == 0 {
                (c.width - indent_offset).max(60.0)
            } else {
                c.width
            };
            cw + 8.0
        })
        .sum();

    let (row_rect, resp) =
        ui.allocate_exact_size(Vec2::new(total_w.max(60.0), row_height), egui::Sense::click());
    let resp = resp.on_hover_text(&rec.path);

    if ui.is_rect_visible(row_rect) {
        let highlight_rect = row_rect.shrink2(Vec2::new(2.0, 1.0));
        if is_selected {
            ui.painter()
                .rect_filled(highlight_rect, 4.0, theme::BG_SELECTED);
            ui.painter().rect_stroke(
                highlight_rect,
                4.0,
                egui::Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(75, 139, 244, 140)),
            );
            let accent_bar = egui::Rect::from_min_max(
                egui::pos2(highlight_rect.left() + 1.0, highlight_rect.top() + 4.0),
                egui::pos2(highlight_rect.left() + 4.0, highlight_rect.bottom() - 4.0),
            );
            ui.painter().rect_filled(accent_bar, 2.0, theme::ACCENT);
        } else if resp.hovered() {
            ui.painter()
                .rect_filled(highlight_rect, 4.0, theme::BG_HOVER);
        } else {
            ui.painter().hline(
                row_rect.x_range(),
                row_rect.bottom(),
                egui::Stroke::new(1.0_f32, theme::BORDER_HAIRLINE),
            );
        }

        let clip = ui.clip_rect();
        let mut x = row_rect.left();

        for (i, col) in visible_cols.iter().enumerate() {
            let col_w = if i == 0 {
                (col.width - indent_offset).max(60.0)
            } else {
                col.width
            };
            let text_rect = egui::Rect::from_min_max(
                egui::pos2(x + 8.0, row_rect.top()),
                egui::pos2((x + col_w - 6.0).max(x + 8.0), row_rect.bottom()),
            );
            let text = if col.id == ColumnId::Name {
                format!("{} {}", category_icon(&rec.category), &rec.name)
            } else {
                let max_chars = ((col_w / 5.0) as usize).max(16);
                format_column_cell(rec, col.id, max_chars)
            };
            let cell_color = if col.id == ColumnId::Name {
                if is_selected {
                    Color32::WHITE
                } else {
                    theme::TEXT_PRIMARY
                }
            } else if is_selected {
                theme::TEXT_PRIMARY
            } else {
                theme::TEXT_SECONDARY
            };
            let galley = egui::WidgetText::from(RichText::new(text).size(font_size).color(cell_color))
                .into_galley(
                    ui,
                    Some(egui::TextWrapMode::Truncate),
                    text_rect.width().max(1.0),
                    egui::TextStyle::Body,
                );
            let pos = egui::pos2(text_rect.left(), row_rect.center().y - galley.size().y * 0.5);
            ui.painter()
                .with_clip_rect(text_rect.intersect(clip))
                .galley(pos, galley, cell_color);

            x += col_w + 8.0;
        }
    }

    if resp.clicked() {
        actions.push(ItemAction::Select(rec.clone()));
    }
    if resp.double_clicked() {
        actions.push(ItemAction::Open(rec.clone()));
    }
    attach_item_context_menu(&resp, rec, actions);
}

fn format_column_cell(rec: &FileRecord, id: ColumnId, max_chars: usize) -> String {
    match id {
        ColumnId::Name => truncate_str(&rec.name, max_chars),
        ColumnId::Drive => rec.drive.clone(),
        ColumnId::Category => rec.category.clone(),
        ColumnId::Extension => {
            if rec.ext.is_empty() {
                "—".to_string()
            } else {
                format!(".{}", rec.ext)
            }
        }
        ColumnId::Size => {
            if rec.is_dir {
                "—".to_string()
            } else {
                format_bytes(rec.size_bytes)
            }
        }
        ColumnId::Duration => format_duration(rec.duration_sec),
        ColumnId::Resolution => format_resolution(rec.width, rec.height),
        ColumnId::FrameWidth => rec.width.map(|v| v.to_string()).unwrap_or_else(|| "—".to_string()),
        ColumnId::FrameHeight => rec.height.map(|v| v.to_string()).unwrap_or_else(|| "—".to_string()),
        ColumnId::Codec => rec.codec.clone().unwrap_or_else(|| "—".to_string()),
        ColumnId::Fps => rec
            .fps
            .map(|f| format!("{:.2} fps", f))
            .unwrap_or_else(|| "—".to_string()),
        ColumnId::Bitrate => rec
            .bitrate_kbps
            .map(|b| format!("{} kbps", b))
            .unwrap_or_else(|| "—".to_string()),
        ColumnId::Modified => format_timestamp(rec.modified_ts),
        ColumnId::Created => format_timestamp(rec.created_ts),
        ColumnId::FolderPath => truncate_str(&rec.parent_dir, max_chars),
        ColumnId::FullPath => truncate_str(&rec.path, max_chars),
    }
}

fn attach_item_context_menu(
    resp: &egui::Response,
    rec: &FileRecord,
    actions: &mut Vec<ItemAction>,
) {
    resp.context_menu(|ui| {
        if ui.button("▶ Open").clicked() {
            actions.push(ItemAction::Open(rec.clone()));
            ui.close_menu();
        }
        if rec.is_dir {
            if ui.button("🔍 Open in Hanap").clicked() {
                actions.push(ItemAction::OpenFolderInCurrentTab(rec.path.clone()));
                ui.close_menu();
            }
            if ui.button("➕ Open in New Tab").clicked() {
                actions.push(ItemAction::OpenFolderInNewTab(rec.path.clone()));
                ui.close_menu();
            }
        } else {
            if ui.button("🔍 Open Parent Folder in Hanap").clicked() {
                actions.push(ItemAction::OpenFolderInCurrentTab(rec.parent_dir.clone()));
                ui.close_menu();
            }
            if ui.button("➕ Open Parent in New Tab").clicked() {
                actions.push(ItemAction::OpenFolderInNewTab(rec.parent_dir.clone()));
                ui.close_menu();
            }
        }
        if ui.button("📂 Open File Location (Explorer)").clicked() {
            actions.push(ItemAction::RevealInExplorer(rec.path.clone()));
            ui.close_menu();
        }
        ui.separator();
        if ui.button("📋 Copy Full Path").clicked() {
            actions.push(ItemAction::CopyText(rec.path.clone(), "full path"));
            ui.close_menu();
        }
        if ui.button("📋 Copy File Name").clicked() {
            actions.push(ItemAction::CopyText(rec.name.clone(), "file name"));
            ui.close_menu();
        }
        if rec.category == "video" && ui.button("🔄 Refresh Preview Frame").clicked() {
            actions.push(ItemAction::RefreshVideoFrame(rec.clone()));
            ui.close_menu();
        }
        ui.separator();
        if ui
            .button(RichText::new("🗑 Move to Recycle Bin").color(theme::DANGER))
            .clicked()
        {
            actions.push(ItemAction::Trash(rec.path.clone()));
            ui.close_menu();
        }
    });
}

fn group_results(results: &[FileRecord], group_by: GroupBy) -> Vec<(String, Vec<usize>)> {
    let now_ts = chrono::Utc::now().timestamp();
    let mut map: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (idx, rec) in results.iter().enumerate() {
        let key = group_label_for(rec, group_by, now_ts);
        map.entry(key).or_default().push(idx);
    }
    map.into_iter().collect()
}

fn category_icon(cat: &str) -> &'static str {
    match cat {
        "video" => "🎬",
        "image" => "🖼",
        "audio" => "🎵",
        "folder" => "📁",
        "archive" => "📦",
        "document" => "📄",
        _ => "•",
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
