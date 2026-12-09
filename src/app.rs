use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering as AtomicOrdering};
use std::sync::Arc;
use std::time::{Duration, Instant, UNIX_EPOCH};

use crossbeam_channel::{Receiver, Sender};
use egui::{Color32, Context, RichText, TextureHandle, Vec2};
use notify::RecommendedWatcher;
use walkdir::WalkDir;

use crate::config::{AppConfig, PreviewScanSpeed};
use crate::foldersize::{is_archive_path, FolderSizes, Report, Totals, Wanted};
use crate::db::{
    map_kind_filter, parse_date_range, parse_size_condition, tokenize_search_text, Database,
};
use crate::duplicates::{is_excluded, load_duplicate_groups, run_duplicate_scan_in_background};
use crate::flourish::SeasonalFlourish;
use crate::models::{
    default_column_specs, BgEvent, ColumnId, ColumnSpec, ConflictResolution, DriveConfig,
    DriveStats, DuplicateGroup, FileCategory, FileRecord, FileTransferProgress, FlourishMode,
    GroupBy, SearchQuery, SortOrder, SqlQueryResult, TabLocation, ViewMode,
};
use crate::scanner::{scan_drive_in_background, start_live_watcher};
use crate::theme;
use crate::thumbs::ThumbLoader;
use crate::util::{
    classify_extension, extract_drive_label, format_bytes, format_duration, format_resolution,
    format_timestamp, group_label_for, install_default_file_manager, install_windows_context_menu,
    is_default_file_manager_installed, is_windows_context_menu_installed, move_to_recycle_bin,
    open_file, open_recycle_bin, remove_windows_context_menu, restore_windows_explorer_default,
    reveal_in_folder,
};
use crate::video::{
    check_ffmpeg_available, probe_pending_videos_in_background, probe_single_video_in_background,
};
use crate::win_fs::{
    autocomplete_folder_paths, compress_to_zip_in_background, create_new_folder,
    create_new_text_file, create_shortcut_in_dir, detect_transfer_conflicts,
    extract_zip_in_background, friendly_type_label, get_clipboard_files, get_known_folders,
    is_hidden_or_system, is_text_previewable, list_subdirectories, list_system_drives, natural_cmp,
    normalize_windows_path, open_properties_dialog, open_terminal_here, open_with_dialog,
    parent_of_path, path_breadcrumbs, permanent_delete, read_directory_entries, read_text_preview,
    rename_entry, run_file_transfer_in_background, set_clipboard_files, watch_single_folder,
    clear_clipboard, clipboard_prefers_move, clipboard_sequence,
    DriveInfo, KnownFolder,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveTab {
    Explorer,
    Duplicates,
    SqlPlayground,
    DrivesAndSettings,
    Guide,
}

#[derive(Debug, Clone)]
struct HistoryEntry {
    location: TabLocation,
    scroll_y: f32,
    primary_selected: Option<String>,
}

#[derive(Debug, Clone)]
enum UndoOp {
    Rename { old_path: String, new_path: String },
    Move { pairs: Vec<(String, String)> },
    NewFolder { path: String },
}

struct PendingTransferConflict {
    sources: Vec<String>,
    dest_dir: String,
    is_cut: bool,
    conflicts: Vec<String>,
    current_idx: usize,
    resolutions: HashMap<String, ConflictResolution>,
    apply_all: bool,
}

struct ExplorerTabState {
    id: usize,
    location: TabLocation,
    back_stack: Vec<HistoryEntry>,
    forward_stack: Vec<HistoryEntry>,
    scroll_y: f32,
    restore_scroll_y: Option<f32>,
    pending_restore_selection: Option<String>,
    scroll_to_selected: bool,
    address_editing: bool,
    address_input: String,
    query: SearchQuery,
    search_all_drives: bool,
    results: Vec<FileRecord>,
    is_offline_archive: bool,
    is_live_searching: bool,
    search_generation: u64,
    selected_paths: HashSet<String>,
    primary_selected: Option<String>,
    selection_anchor: Option<usize>,
    dirty: bool,
}

impl ExplorerTabState {
    fn new(id: usize, initial_location: TabLocation) -> Self {
        let mut query = SearchQuery::default();
        query.folder_filter = match &initial_location {
            TabLocation::Folder(p) => Some(p.clone()),
            _ => None,
        };
        Self {
            id,
            location: initial_location,
            back_stack: Vec::new(),
            forward_stack: Vec::new(),
            scroll_y: 0.0,
            restore_scroll_y: None,
            pending_restore_selection: None,
            scroll_to_selected: false,
            address_editing: false,
            address_input: String::new(),
            query,
            search_all_drives: false,
            results: Vec::new(),
            is_offline_archive: false,
            is_live_searching: false,
            search_generation: 0,
            selected_paths: HashSet::new(),
            primary_selected: None,
            selection_anchor: None,
            dirty: true,
        }
    }

    fn is_searching(&self) -> bool {
        !self.query.text.trim().is_empty()
            || self.query.category != FileCategory::All
            || self.location == TabLocation::AllIndexed
    }

    fn current_folder(&self) -> Option<&str> {
        match &self.location {
            TabLocation::Folder(p) => Some(p.as_str()),
            _ => None,
        }
    }

    fn navigate_to(&mut self, loc: TabLocation, push_history: bool) {
        if push_history && self.location != loc {
            self.back_stack.push(HistoryEntry {
                location: self.location.clone(),
                scroll_y: self.scroll_y,
                primary_selected: self.primary_selected.clone(),
            });
            self.forward_stack.clear();
        }
        self.location = loc;
        self.query.text.clear();
        self.query.category = FileCategory::All;
        self.query.drive_filter = None;
        self.query.folder_filter = self.current_folder().map(|s| s.to_string());
        self.address_editing = false;
        self.selected_paths.clear();
        self.primary_selected = None;
        self.selection_anchor = None;
        self.scroll_y = 0.0;
        self.restore_scroll_y = Some(0.0);
        self.scroll_to_selected = false;
        self.is_live_searching = false;
        self.is_offline_archive = false;
        self.dirty = true;
    }

    fn title(&self) -> String {
        if !self.query.text.trim().is_empty() {
            return format!("🔍 \"{}\"", truncate_str(self.query.text.trim(), 16));
        }
        match &self.location {
            TabLocation::ThisPc => "🖥 This PC".to_string(),
            TabLocation::AllIndexed => "⭐ All Indexed".to_string(),
            TabLocation::Folder(folder) => {
                let trimmed = folder.trim().trim_end_matches(['\\', '/']);
                if trimmed.len() == 2 && trimmed.ends_with(':') {
                    format!("💾 {}\\", trimmed)
                } else if let Some(last) = Path::new(trimmed).file_name().and_then(|s| s.to_str())
                {
                    format!("📁 {}", truncate_str(last, 18))
                } else {
                    format!("📁 {}", truncate_str(folder, 18))
                }
            }
        }
    }
}

enum ItemAction {
    Select {
        idx: usize,
        rec: FileRecord,
        ctrl: bool,
        shift: bool,
    },
    ToggleCheck {
        idx: usize,
        rec: FileRecord,
    },
    Open(FileRecord),
    OpenWith(String),
    OpenFolderInCurrentTab(String),
    OpenFolderInNewTab(String),
    RevealInExplorer(String),
    CopyText(String, &'static str),
    CopyFiles(Vec<String>),
    CutFiles(Vec<String>),
    PasteInto(String),
    CompressZip(Vec<String>),
    ExtractZip(String),
    CreateShortcut(String),
    BeginRename(FileRecord),
    PinFolder(String),
    UnpinFolder(String),
    RefreshVideoFrame(FileRecord),
    Trash(Vec<String>),
    RequestPermanentDelete(Vec<String>),
    OpenProperties(String),
    ExcludeFromDuplicates(String),
    /// The clicked item first, then the rest of the selection.
    WindowsMenu(Vec<String>),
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

    // Explorer tabs
    search_tabs: Vec<ExplorerTabState>,
    active_search_tab: usize,
    next_tab_id: usize,
    focus_search_once: bool,
    focus_address_once: bool,
    last_grid_cols: usize,

    // Async texture & thumbnail loading
    thumb_loader: ThumbLoader,
    pending_thumbs: HashSet<String>,
    textures: HashMap<String, TextureHandle>,
    failed_textures: HashSet<String>,
    probing_ids: HashSet<i64>,

    // Native Windows drives, Quick Access & Navigation tree
    system_drives: Vec<DriveInfo>,
    known_folders: Vec<KnownFolder>,
    selected_drive_root: Option<String>,
    tree_expanded: HashSet<String>,
    tree_children_cache: HashMap<String, Vec<(String, String)>>,

    // File clipboard, inline rename, undo/redo, drag/marquee & modals
    clipboard_paths: Vec<String>,
    clipboard_is_cut: bool,
    /// Ctrl+V detection (see track_paste_key).
    plain_v_down: bool,
    ctrl_seen_at: Option<Instant>,
    paste_key_pressed: bool,
    /// Clipboard counter at the last Ctrl+C / Ctrl+X, to confirm a text copy.
    copy_check: Option<u32>,
    inline_rename: Option<(String, String)>,
    inline_rename_focus: bool,
    undo_stack: Vec<UndoOp>,
    redo_stack: Vec<UndoOp>,
    typeahead_buf: String,
    typeahead_last: Option<Instant>,
    marquee_start: Option<egui::Pos2>,
    marquee_additive: bool,
    frame_item_rects: Vec<(String, egui::Rect)>,
    dragging_paths: Option<Vec<String>>,
    drop_target_folder: Option<String>,
    dragging_col: Option<usize>,
    address_suggestions: Vec<String>,
    address_suggestions_for: String,
    transfer_conflict: Option<PendingTransferConflict>,
    active_transfer: Option<FileTransferProgress>,
    transfer_cancel: Arc<AtomicBool>,
    confirm_perm_delete: Option<Vec<String>>,
    text_preview_cache: Option<(String, String, bool)>,
    folder_sizes: FolderSizes,
    select_address_once: bool,
    dup_exclude_input: String,
    #[cfg(windows)]
    shell_menu: crate::shell_menu::ShellMenu,

    // Duplicates state
    duplicate_groups: Vec<DuplicateGroup>,
    selected_dup_group: Option<usize>,
    dup_scanning: bool,
    dup_progress_text: String,
    dup_progress_frac: f32,
    dup_pause: Arc<AtomicBool>,
    dup_cancel: Arc<AtomicBool>,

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
    default_fm_installed: bool,

    // Background workers & live watchers
    bg_tx: Sender<BgEvent>,
    bg_rx: Receiver<BgEvent>,
    _watcher: Option<RecommendedWatcher>,
    active_folder_watcher: Option<(String, RecommendedWatcher)>,
    video_batch_running: bool,
    video_batch_cancel: Arc<AtomicBool>,
    video_batch_pause: Arc<AtomicBool>,
    video_batch_run_id: u64,
    /// Live preview scan speed (read by the worker before each video).
    video_batch_speed: Arc<AtomicU8>,
    /// Last time a preview-scan tick refreshed the folder view (throttled so the scan does not slow browsing).
    video_batch_last_refresh: Instant,
    status_line: String,

    // Seasonal flourish
    flourish: SeasonalFlourish,

    // Windows "Choose Details" column editor modal
    show_choose_details: bool,
    choose_details_selected: usize,
}

impl HanapApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        initial_folder: Option<String>,
        select_file: Option<String>,
    ) -> Self {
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
        let default_fm_installed = is_default_file_manager_installed();
        let system_drives = list_system_drives();
        let known_folders = get_known_folders();

        let initial_location = match initial_folder {
            Some(ref f) if !f.trim().is_empty() => TabLocation::Folder(normalize_windows_path(f)),
            _ => TabLocation::ThisPc,
        };

        let status_line = match &initial_location {
            TabLocation::Folder(f) => format!("Opened folder: {}", f),
            _ => "Ready — browse This PC or search across your indexed drives.".to_string(),
        };

        let first_tab = ExplorerTabState::new(1, initial_location);

        let mut app = Self {
            config,
            db,
            active_tab: ActiveTab::Explorer,
            search_tabs: vec![first_tab],
            active_search_tab: 0,
            next_tab_id: 2,
            focus_search_once: false,
            focus_address_once: false,
            last_grid_cols: 4,
            thumb_loader: ThumbLoader::new(),
            pending_thumbs: HashSet::new(),
            textures: HashMap::new(),
            failed_textures: HashSet::new(),
            probing_ids: HashSet::new(),
            system_drives,
            known_folders,
            selected_drive_root: None,
            tree_expanded: HashSet::new(),
            tree_children_cache: HashMap::new(),
            clipboard_paths: Vec::new(),
            clipboard_is_cut: false,
            plain_v_down: false,
            ctrl_seen_at: None,
            paste_key_pressed: false,
            copy_check: None,
            inline_rename: None,
            inline_rename_focus: false,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            typeahead_buf: String::new(),
            typeahead_last: None,
            marquee_start: None,
            marquee_additive: false,
            frame_item_rects: Vec::new(),
            dragging_paths: None,
            drop_target_folder: None,
            dragging_col: None,
            address_suggestions: Vec::new(),
            address_suggestions_for: String::new(),
            transfer_conflict: None,
            active_transfer: None,
            transfer_cancel: Arc::new(AtomicBool::new(false)),
            confirm_perm_delete: None,
            text_preview_cache: None,
            folder_sizes: FolderSizes::default(),
            select_address_once: false,
            dup_exclude_input: String::new(),
            #[cfg(windows)]
            shell_menu: Default::default(),
            duplicate_groups: Vec::new(),
            selected_dup_group: None,
            dup_scanning: false,
            dup_progress_text: String::new(),
            dup_progress_frac: 0.0,
            dup_pause: Arc::new(AtomicBool::new(false)),
            dup_cancel: Arc::new(AtomicBool::new(false)),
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
            default_fm_installed,
            bg_tx,
            bg_rx,
            _watcher: watcher,
            active_folder_watcher: None,
            video_batch_running: false,
            video_batch_cancel: Arc::new(AtomicBool::new(false)),
            video_batch_pause: Arc::new(AtomicBool::new(false)),
            video_batch_run_id: 0,
            video_batch_speed: Arc::new(AtomicU8::new(PreviewScanSpeed::Gentle.as_u8())),
            video_batch_last_refresh: Instant::now(),
            status_line,
            flourish: SeasonalFlourish::new(),
            show_choose_details: false,
            choose_details_selected: 0,
        };

        app.video_batch_speed
            .store(app.config.preview_scan_speed.as_u8(), AtomicOrdering::Relaxed);
        app.refresh_stats();
        app.refresh_active_tab();
        app.sync_active_folder_watcher();
        if let Some(f) = select_file {
            // Window opened by Show in Hanap: select the file in its folder.
            app.reveal_in_hanap(&f);
        }
        if let Some(ref db) = app.db {
            if let Ok(groups) = load_duplicate_groups(
                db,
                (app.config.duplicate_min_kb * 1024) as i64,
                &app.config.duplicate_excluded_folders,
            )
            {
                app.duplicate_groups = groups;
            }
        }
        app
    }

    fn open_new_explorer_tab(&mut self, location: TabLocation) {
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        let tab = ExplorerTabState::new(id, location);
        self.search_tabs.push(tab);
        self.active_search_tab = self.search_tabs.len() - 1;
        self.active_tab = ActiveTab::Explorer;
        self.selected_drive_root = None;
        self.inline_rename = None;
        self.refresh_active_tab();
        self.sync_active_folder_watcher();
    }

    fn close_explorer_tab(&mut self, idx: usize) {
        if self.search_tabs.len() <= 1 || idx >= self.search_tabs.len() {
            return;
        }
        self.search_tabs.remove(idx);
        if self.active_search_tab >= self.search_tabs.len() {
            self.active_search_tab = self.search_tabs.len() - 1;
        }
        self.inline_rename = None;
        self.refresh_active_tab();
        self.sync_active_folder_watcher();
    }

    fn navigate_active_tab(&mut self, loc: TabLocation, push_history: bool) {
        self.selected_drive_root = None;
        self.inline_rename = None;
        self.search_tabs[self.active_search_tab].navigate_to(loc, push_history);
        self.refresh_active_tab();
        self.sync_active_folder_watcher();
    }

    fn go_back(&mut self) {
        let tab = &mut self.search_tabs[self.active_search_tab];
        if let Some(prev) = tab.back_stack.pop() {
            tab.forward_stack.push(HistoryEntry {
                location: tab.location.clone(),
                scroll_y: tab.scroll_y,
                primary_selected: tab.primary_selected.clone(),
            });
            tab.navigate_to(prev.location, false);
            tab.restore_scroll_y = Some(prev.scroll_y);
            tab.pending_restore_selection = prev.primary_selected;
            self.selected_drive_root = None;
            self.inline_rename = None;
            self.refresh_active_tab();
            self.sync_active_folder_watcher();
        }
    }

    fn go_forward(&mut self) {
        let tab = &mut self.search_tabs[self.active_search_tab];
        if let Some(next) = tab.forward_stack.pop() {
            tab.back_stack.push(HistoryEntry {
                location: tab.location.clone(),
                scroll_y: tab.scroll_y,
                primary_selected: tab.primary_selected.clone(),
            });
            tab.navigate_to(next.location, false);
            tab.restore_scroll_y = Some(next.scroll_y);
            tab.pending_restore_selection = next.primary_selected;
            self.selected_drive_root = None;
            self.inline_rename = None;
            self.refresh_active_tab();
            self.sync_active_folder_watcher();
        }
    }

    fn sync_active_folder_watcher(&mut self) {
        let target = self.search_tabs[self.active_search_tab]
            .current_folder()
            .map(|s| s.to_string());
        let cur = self
            .active_folder_watcher
            .as_ref()
            .map(|(p, _)| p.clone());
        if cur == target {
            return;
        }
        self.active_folder_watcher = target.and_then(|dir| {
            let p = Path::new(&dir);
            watch_single_folder(p, self.bg_tx.clone()).map(|w| (dir, w))
        });
    }

    fn go_up(&mut self) {
        let loc = self.search_tabs[self.active_search_tab].location.clone();
        match loc {
            TabLocation::Folder(path) => {
                if let Some(parent) = parent_of_path(&path) {
                    self.navigate_active_tab(TabLocation::Folder(parent), true);
                } else {
                    self.navigate_active_tab(TabLocation::ThisPc, true);
                }
            }
            TabLocation::AllIndexed => {
                self.navigate_active_tab(TabLocation::ThisPc, true);
            }
            TabLocation::ThisPc => {}
        }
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

    fn refresh_active_tab(&mut self) {
        let idx = self.active_search_tab.min(self.search_tabs.len() - 1);
        let tab_id = self.search_tabs[idx].id;
        let loc = self.search_tabs[idx].location.clone();
        let searching = self.search_tabs[idx].is_searching();
        let search_all = self.search_tabs[idx].search_all_drives;
        let show_hidden = self.config.show_hidden_files;
        let query = self.search_tabs[idx].query.clone();

        if searching {
            self.search_tabs[idx].is_offline_archive = false;
            if let TabLocation::Folder(ref dir) = loc {
                if !search_all {
                    let dir_exists = Path::new(dir).exists();
                    let has_indexed = self
                        .db
                        .as_ref()
                        .map(|d| d.has_indexed_files_in_folder(dir))
                        .unwrap_or(false);

                    if !dir_exists || has_indexed {
                        let mut scoped = query.clone();
                        scoped.folder_filter = Some(dir.clone());
                        scoped.drive_filter = None;
                        if let Some(ref db) = self.db {
                            match db.search(&scoped) {
                                Ok(rows) => {
                                    self.search_tabs[idx].results = rows;
                                    self.search_tabs[idx].is_live_searching = false;
                                }
                                Err(e) => self.status_line = format!("Search error: {}", e),
                            }
                        }
                        self.search_tabs[idx].dirty = false;
                        return;
                    } else {
                        // Folder is not indexed in SQLite: run fast WalkDir search in background
                        self.search_tabs[idx].search_generation += 1;
                        let gen = self.search_tabs[idx].search_generation;
                        self.search_tabs[idx].is_live_searching = true;
                        self.search_tabs[idx].dirty = false;
                        launch_live_disk_search(
                            tab_id,
                            gen,
                            dir.clone(),
                            query,
                            show_hidden,
                            self.config.ignored_folder_names.clone(),
                            self.bg_tx.clone(),
                        );
                        return;
                    }
                }
            }

            // Global search across all indexed drives
            let mut global_q = query.clone();
            global_q.folder_filter = None;
            if let Some(ref db) = self.db {
                match db.search(&global_q) {
                    Ok(rows) => {
                        self.search_tabs[idx].results = rows;
                        self.search_tabs[idx].is_live_searching = false;
                    }
                    Err(e) => self.status_line = format!("Search error: {}", e),
                }
            }
            self.search_tabs[idx].dirty = false;
            return;
        }

        // Browsing mode (not searching)
        match loc {
            TabLocation::ThisPc => {
                self.search_tabs[idx].results.clear();
                self.search_tabs[idx].is_offline_archive = false;
                self.search_tabs[idx].is_live_searching = false;
                self.search_tabs[idx].dirty = false;
            }
            TabLocation::AllIndexed => {
                self.search_tabs[idx].is_offline_archive = false;
                self.search_tabs[idx].is_live_searching = false;
                if let Some(ref db) = self.db {
                    if let Ok(rows) = db.search(&query) {
                        self.search_tabs[idx].results = rows;
                    }
                }
                self.search_tabs[idx].dirty = false;
            }
            TabLocation::Folder(dir) => {
                self.search_tabs[idx].is_live_searching = false;
                let dir_path = Path::new(&dir);
                if dir_path.exists() {
                    self.search_tabs[idx].is_offline_archive = false;
                    match read_directory_entries(dir_path, show_hidden) {
                        Ok(mut entries) => {
                            if let Some(ref db) = self.db {
                                if let Ok(meta_map) = db.get_metadata_for_dir(&dir) {
                                    for rec in &mut entries {
                                        if let Some(m) = meta_map.get(&rec.path.to_ascii_lowercase()) {
                                            rec.id = m.id;
                                            rec.duration_sec = m.duration_sec;
                                            rec.width = m.width;
                                            rec.height = m.height;
                                            rec.codec = m.codec.clone();
                                            rec.fps = m.fps;
                                            rec.bitrate_kbps = m.bitrate_kbps;
                                            rec.thumb_path = m.thumb_path.clone();
                                            rec.probe_status = m.probe_status.clone();
                                        }
                                    }
                                }
                            }
                            sort_records(&mut entries, query.sort_field, query.sort_order);
                            self.search_tabs[idx].results = entries;
                        }
                        Err(e) => {
                            self.search_tabs[idx].results.clear();
                            self.status_line = e;
                        }
                    }
                } else {
                    // Offline archive drive fallback from SQLite
                    self.search_tabs[idx].is_offline_archive = true;
                    if let Some(ref db) = self.db {
                        match db.list_children_from_index(&dir) {
                            Ok(mut entries) => {
                                sort_records(&mut entries, query.sort_field, query.sort_order);
                                self.search_tabs[idx].results = entries;
                            }
                            Err(e) => {
                                self.search_tabs[idx].results.clear();
                                self.status_line = e;
                            }
                        }
                    }
                }
                self.search_tabs[idx].dirty = false;
            }
        }

        if let Some(sel_path) = self.search_tabs[idx].pending_restore_selection.take() {
            if let Some(pos) = self.search_tabs[idx]
                .results
                .iter()
                .position(|r| r.path.eq_ignore_ascii_case(&sel_path))
            {
                let real_path = self.search_tabs[idx].results[pos].path.clone();
                self.search_tabs[idx].selected_paths.clear();
                self.search_tabs[idx].selected_paths.insert(real_path.clone());
                self.search_tabs[idx].primary_selected = Some(real_path);
                self.search_tabs[idx].selection_anchor = Some(pos);
            }
        }
    }

    fn process_bg_events(&mut self, ctx: &Context) {
        let mut need_refresh = false;
        let mut need_stats = false;

        // Drain async decoded thumbnail images
        while let Some((path, img_opt)) = self.thumb_loader.try_recv() {
            self.pending_thumbs.remove(&path);
            if self.textures.len() > 320 {
                self.textures.clear();
            }
            match img_opt {
                Some(img) => {
                    let handle = ctx.load_texture(&path, img, egui::TextureOptions::LINEAR);
                    self.textures.insert(path, handle);
                }
                None => {
                    self.failed_textures.insert(path);
                }
            }
        }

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
                    self.folder_sizes.invalidate();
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
                    if !self.video_batch_running {
                        // Late tick from a stopped worker: keep the "stopped" message.
                    } else if remaining == 0 {
                        self.video_batch_running = false;
                        self.status_line = format!(
                            "Video preview scan complete ({} videos processed).",
                            processed
                        );
                    } else {
                        self.status_line = format!(
                            "Reading video lengths & previews ({}): {} done, {} remaining...",
                            self.config.preview_scan_speed.label(),
                            processed,
                            remaining
                        );
                    }
                    // Reloading the open folder every few videos is what made browsing sluggish;
                    // refresh at most every 20 s while the scan runs (the end of the scan always refreshes).
                    if remaining == 0
                        || self.video_batch_last_refresh.elapsed() >= Duration::from_secs(20)
                    {
                        self.video_batch_last_refresh = Instant::now();
                        need_refresh = true;
                        need_stats = true;
                    }
                }
                BgEvent::VideoBatchEnded {
                    run_id,
                    processed,
                    remaining,
                    stopped,
                } => {
                    // Only the current run may change the button state.
                    if run_id == self.video_batch_run_id {
                        let was_running = self.video_batch_running;
                        self.video_batch_running = false;
                        self.video_batch_pause.store(false, AtomicOrdering::Relaxed);
                        if stopped {
                            if was_running {
                                self.status_line = format!(
                                    "Preview scan ended early ({} done). Previews made so far are kept.",
                                    processed
                                );
                            }
                        } else if remaining == 0 {
                            self.status_line = format!(
                                "Video preview scan complete ({} videos processed).",
                                processed
                            );
                        } else {
                            self.status_line = format!(
                                "Preview scan finished ({} done). {} videos could not be read and are still pending.",
                                processed, remaining
                            );
                        }
                    }
                    need_refresh = true;
                    need_stats = true;
                }
                BgEvent::DuplicateProgress { stage, done, total } => {
                    self.dup_progress_text = format!("{} ({}/{})", stage, done, total);
                    self.dup_progress_frac = if total > 0 {
                        (done as f32 / total as f32).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    self.status_line = self.dup_progress_text.clone();
                }
                BgEvent::DuplicateFailed(msg) => {
                    self.dup_scanning = false;
                    self.dup_pause.store(false, AtomicOrdering::Relaxed);
                    self.dup_progress_text.clear();
                    self.status_line = msg;
                }
                BgEvent::DuplicateFinished { groups, stopped } => {
                    self.dup_scanning = false;
                    self.dup_pause.store(false, AtomicOrdering::Relaxed);
                    let total_wasted: i64 = groups.iter().map(|g| g.wasted_bytes()).sum();
                    self.status_line = if stopped {
                        format!(
                            "Duplicate scan stopped. Showing {} groups confirmed so far ({} recoverable). Checks already done are kept, so the next scan continues from there.",
                            groups.len(),
                            format_bytes(total_wasted)
                        )
                    } else {
                        format!(
                            "Duplicate scan complete: {} groups ({} recoverable).",
                            groups.len(),
                            format_bytes(total_wasted)
                        )
                    };
                    self.dup_progress_text.clear();
                    // The list may have been edited while the scan ran.
                    let mut groups = groups;
                    for g in &mut groups {
                        g.files
                            .retain(|f| !is_excluded(&f.path, &self.config.duplicate_excluded_folders));
                    }
                    groups.retain(|g| g.files.len() > 1);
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
                BgEvent::FileOpProgress(msg) => {
                    self.status_line = msg;
                }
                BgEvent::FileOpFinished { message, dest_dir } => {
                    self.status_line = message;
                    self.folder_sizes.invalidate();
                    self.finish_cut();
                    self.invalidate_tree_cache_for(&dest_dir);
                    self.system_drives = list_system_drives();
                    need_refresh = true;
                    need_stats = true;
                }
                BgEvent::FileTransferTick(prog) => {
                    self.active_transfer = Some(prog);
                }
                BgEvent::FileTransferFinished {
                    message,
                    dest_dir,
                    moved_pairs,
                } => {
                    self.active_transfer = None;
                    self.status_line = message;
                    self.folder_sizes.invalidate();
                    if !moved_pairs.is_empty() {
                        self.undo_stack.push(UndoOp::Move { pairs: moved_pairs });
                        self.redo_stack.clear();
                    }
                    self.finish_cut();
                    self.invalidate_tree_cache_for(&dest_dir);
                    self.system_drives = list_system_drives();
                    need_refresh = true;
                    need_stats = true;
                }
                BgEvent::ShellClipboardChanged => {
                    // Let Paste use what Windows now holds, not an older Hanap copy.
                    self.clipboard_paths.clear();
                    self.clipboard_is_cut = false;
                }
                BgEvent::ActiveDirChanged => {
                    if let Some(dir) = self.search_tabs[self.active_search_tab]
                        .current_folder()
                        .map(|s| s.to_string())
                    {
                        self.invalidate_tree_cache_for(&dir);
                    }
                    need_refresh = true;
                }
                BgEvent::LiveSearchResults {
                    tab_id,
                    generation,
                    mut records,
                } => {
                    if let Some(tab) = self.search_tabs.iter_mut().find(|t| t.id == tab_id) {
                        if tab.search_generation == generation {
                            sort_records(&mut records, tab.query.sort_field, tab.query.sort_order);
                            tab.results = records;
                            tab.is_live_searching = false;
                        }
                    }
                }
            }
        }

        if need_stats {
            self.refresh_stats();
        }
        if need_refresh {
            self.mark_all_tabs_dirty();
            self.refresh_active_tab();
        }

        if !self.pending_thumbs.is_empty()
            || self.active_transfer.is_some()
            || self.search_tabs.iter().any(|t| t.is_live_searching)
        {
            ctx.request_repaint_after(Duration::from_millis(60));
        }
    }

    fn invalidate_tree_cache_for(&mut self, folder: &str) {
        self.tree_children_cache.remove(folder);
        if let Some(parent) = parent_of_path(folder) {
            self.tree_children_cache.remove(&parent);
        }
    }

    fn get_or_load_thumb(&mut self, image_path: &str, max_dim: u32) -> Option<TextureHandle> {
        if let Some(tex) = self.textures.get(image_path) {
            return Some(tex.clone());
        }
        if self.failed_textures.contains(image_path) {
            return None;
        }
        if !self.pending_thumbs.contains(image_path) && self.pending_thumbs.len() < 24 {
            self.pending_thumbs.insert(image_path.to_string());
            self.thumb_loader.request(image_path.to_string(), max_dim);
        }
        None
    }

    fn request_video_probe(&mut self, file: &FileRecord) {
        if file.category != "video" || file.id <= 0 || self.probing_ids.contains(&file.id) {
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
        // Fresh flags per run: a worker still finishing its last video after Stop can never be revived.
        self.video_batch_cancel = Arc::new(AtomicBool::new(false));
        self.video_batch_pause = Arc::new(AtomicBool::new(false));
        self.video_batch_run_id += 1;
        self.video_batch_running = true;
        self.video_batch_last_refresh = Instant::now();
        self.status_line = format!(
            "Reading video lengths & generating previews in background ({})...",
            self.config.preview_scan_speed.label()
        );
        probe_pending_videos_in_background(
            self.config.db_path(),
            self.config.thumbs_dir(),
            self.config.ffmpeg_dir.clone(),
            self.video_batch_cancel.clone(),
            self.video_batch_pause.clone(),
            self.video_batch_speed.clone(),
            self.video_batch_run_id,
            self.bg_tx.clone(),
        );
    }

    /// Opens a separate Hanap window at the file's folder with the file selected.
    fn open_in_new_hanap_window(&mut self, path: &str) {
        let name = Path::new(path)
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| path.to_string());
        let exe = match std::env::current_exe() {
            Ok(e) => e,
            Err(e) => {
                self.status_line = format!("Could not find Hanap's own program file: {}", e);
                return;
            }
        };
        match std::process::Command::new(exe).arg("--select").arg(path).spawn() {
            Ok(_) => self.status_line = format!("Opened a new Hanap window at {}.", name),
            Err(e) => self.status_line = format!("Could not open a new Hanap window: {}", e),
        }
    }

    /// Preview scan speed choice. Same control in Drives & Settings and in the bottom bar.
    fn ui_preview_speed_picker(&mut self, ui: &mut egui::Ui) {
        ui.label("Preview scan speed:");
        for s in PreviewScanSpeed::ALL {
            if ui
                .selectable_label(self.config.preview_scan_speed == s, s.label())
                .on_hover_text(s.tooltip())
                .clicked()
                && self.config.preview_scan_speed != s
            {
                self.config.preview_scan_speed = s;
                self.video_batch_speed.store(s.as_u8(), AtomicOrdering::Relaxed);
                let _ = self.config.save();
                self.status_line = format!("Preview scan speed: {}.", s.label());
            }
        }
    }

    /// Shows a file inside Hanap: opens its folder in the active Seeker tab and selects it.
    fn reveal_in_hanap(&mut self, path: &str) {
        let norm = normalize_windows_path(path);
        let file_name = Path::new(&norm)
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| norm.clone());
        let Some(parent) = Path::new(&norm)
            .parent()
            .map(|p| p.to_string_lossy().to_string())
            .filter(|p| !p.is_empty())
        else {
            self.status_line = format!("Could not work out the folder for {}", norm);
            return;
        };
        self.active_tab = ActiveTab::Explorer;
        let idx = self.active_search_tab.min(self.search_tabs.len() - 1);
        self.active_search_tab = idx;
        self.selected_drive_root = None;
        self.inline_rename = None;
        self.search_tabs[idx].navigate_to(TabLocation::Folder(normalize_windows_path(&parent)), true);
        self.search_tabs[idx].pending_restore_selection = Some(norm.clone());
        self.refresh_active_tab();
        self.sync_active_folder_watcher();
        let tab = &mut self.search_tabs[idx];
        let found = tab
            .primary_selected
            .as_deref()
            .map(|p| p.eq_ignore_ascii_case(&norm))
            .unwrap_or(false);
        if found {
            tab.scroll_to_selected = true;
            self.status_line = format!("Showing {} in Seeker.", file_name);
        } else {
            self.status_line = format!(
                "Opened its folder, but {} is not shown (moved, deleted, hidden, or drive offline).",
                file_name
            );
        }
    }

    #[cfg(windows)]
    fn show_windows_menu(&mut self, mut paths: Vec<String>) {
        use crate::shell_menu::Target;
        // Windows builds one menu per folder, so a selection spread across folders (search
        // results) falls back to the clicked item.
        let parent = paths.first().and_then(|p| parent_of_path(p));
        let total = paths.len();
        paths.retain(|p| parent_of_path(p) == parent);
        if paths.len() != total {
            paths.truncate(1);
            self.status_line =
                "Selected items are in different folders: Windows menu is for the clicked item only."
                    .to_string();
        }
        if let Err(e) = self.shell_menu.show(Target::Items(paths), &self.bg_tx) {
            self.status_line = e;
        }
    }

    #[cfg(windows)]
    fn show_windows_background_menu(&mut self, dir: String) {
        let target = crate::shell_menu::Target::Background(dir);
        if let Err(e) = self.shell_menu.show(target, &self.bg_tx) {
            self.status_line = e;
        }
    }

    #[cfg(not(windows))]
    fn show_windows_menu(&mut self, _paths: Vec<String>) {}

    #[cfg(not(windows))]
    fn show_windows_background_menu(&mut self, _dir: String) {}

    fn exclude_from_duplicates(&mut self, folder: &str) {
        let folder = normalize_windows_path(folder.trim().trim_matches('"'));
        if !Path::new(&folder).is_absolute() {
            self.status_line = "Type a full folder path, such as E:\\Videos.".to_string();
            return;
        }
        if is_excluded(&folder, &self.config.duplicate_excluded_folders) {
            self.status_line = format!("Already excluded from Duplicates: {}", folder);
            return;
        }
        self.status_line = format!("Excluded from Duplicates: {}", folder);
        self.config.duplicate_excluded_folders.push(folder);
        self.dup_exclusions_changed();
    }

    fn dup_exclusions_changed(&mut self) {
        if let Err(e) = self.config.save() {
            self.status_line = format!("Excluded folders were not saved: {}", e);
        }
        self.reload_duplicate_groups();
    }

    /// Shows the matches already confirmed, minus excluded folders.
    fn reload_duplicate_groups(&mut self) {
        let Some(ref db) = self.db else {
            return;
        };
        match load_duplicate_groups(
            db,
            (self.config.duplicate_min_kb * 1024) as i64,
            &self.config.duplicate_excluded_folders,
        ) {
            Ok(groups) => {
                self.duplicate_groups = groups;
                self.selected_dup_group = (!self.duplicate_groups.is_empty()).then_some(0);
            }
            Err(e) => self.status_line = format!("Could not reload duplicates: {}", e),
        }
    }

    fn ui_duplicate_exclusions(&mut self, ui: &mut egui::Ui) {
        let title = format!("Excluded folders ({})", self.config.duplicate_excluded_folders.len());
        let mut add = false;
        let mut remove: Option<usize> = None;
        egui::CollapsingHeader::new(title)
            .id_salt("dup_excluded")
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut self.dup_exclude_input)
                            .desired_width(420.0)
                            .hint_text("Type or paste a folder path"),
                    );
                    crate::ui_icons::text_menu(&resp, &mut self.dup_exclude_input);
                    let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let has_text = !self.dup_exclude_input.trim().is_empty();
                    let clicked = crate::ui_icons::button(
                        ui,
                        crate::ui_icons::Icon::NewFolder,
                        "Exclude this folder (Enter)",
                        has_text,
                    )
                    .clicked();
                    add = has_text && (enter || clicked);
                });
                egui::ScrollArea::vertical().max_height(120.0).show(ui, |ui| {
                    for (i, folder) in self.config.duplicate_excluded_folders.iter().enumerate() {
                        ui.horizontal(|ui| {
                            if ui.small_button("×").on_hover_text("Stop excluding").clicked() {
                                remove = Some(i);
                            }
                            crate::ui_icons::copy_menu(&ui.label(folder), &[("folder path", folder)]);
                        });
                    }
                });
            });
        if add {
            let folder = std::mem::take(&mut self.dup_exclude_input);
            self.exclude_from_duplicates(&folder);
        }
        if let Some(i) = remove {
            let folder = self.config.duplicate_excluded_folders.remove(i);
            self.status_line = format!(
                "No longer excluded: {}. Scan again to check files not compared before.",
                folder
            );
            self.dup_exclusions_changed();
        }
    }

    /// After a move, forget the cut files (and clear them from the clipboard, as Explorer does).
    fn finish_cut(&mut self) {
        if !self.clipboard_is_cut
            || self.clipboard_paths.iter().any(|p| Path::new(p).exists())
        {
            return;
        }
        if get_clipboard_files() == self.clipboard_paths {
            clear_clipboard();
        }
        self.clipboard_paths.clear();
        self.clipboard_is_cut = false;
    }

    /// Ctrl+V never arrives as a key press (and with files on the clipboard nothing arrives at
    /// all), only the V release does. A release with no ordinary V press before it is a paste.
    fn track_paste_key(&mut self, ctx: &Context) {
        let (command, v_events) = ctx.input(|i| {
            let v: Vec<(bool, bool)> = i
                .events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::Key { key: egui::Key::V, pressed, modifiers, .. } => {
                        Some((*pressed, modifiers.command))
                    }
                    _ => None,
                })
                .collect();
            (i.modifiers.command, v)
        });
        if command {
            self.ctrl_seen_at = Some(Instant::now());
        }
        self.paste_key_pressed = false;
        for (pressed, ctrl_on_event) in v_events {
            if pressed {
                self.plain_v_down = true;
            } else {
                // Ctrl may be let go a moment before V.
                let ctrl_recent = ctrl_on_event
                    || self
                        .ctrl_seen_at
                        .is_some_and(|t| t.elapsed() < Duration::from_millis(700));
                self.paste_key_pressed |= !self.plain_v_down && ctrl_recent;
                self.plain_v_down = false;
            }
        }
    }

    /// Says "Copied" when highlighted or typed text went to the clipboard.
    fn confirm_text_copy(&mut self, ctx: &Context) {
        if let Some(before) = self.copy_check.take() {
            if clipboard_sequence() != before && get_clipboard_files().is_empty() {
                self.status_line = "Copied text to clipboard.".to_string();
                self.clipboard_paths.clear();
                self.clipboard_is_cut = false;
            }
        }
        let copying = ctx.input(|i| {
            i.events
                .iter()
                .any(|e| matches!(e, egui::Event::Copy | egui::Event::Cut))
        });
        if copying {
            self.copy_check = Some(clipboard_sequence());
            ctx.request_repaint_after(Duration::from_millis(50));
        }
        let note_id = crate::ui_icons::copied_note_id();
        if let Some(note) = ctx.data_mut(|d| d.remove_temp::<String>(note_id)) {
            self.status_line = note;
        }
    }

    fn trash_paths(&mut self, paths: &[String]) {
        if paths.is_empty() {
            return;
        }
        let mut trashed = 0usize;
        let mut last_err: Option<String> = None;
        for p in paths {
            match move_to_recycle_bin(p) {
                Ok(()) => {
                    trashed += 1;
                    if let Some(ref db) = self.db {
                        let _ = db.delete_by_path(p);
                    }
                    if let Some(parent) = parent_of_path(p) {
                        self.invalidate_tree_cache_for(&parent);
                    }
                }
                Err(e) => last_err = Some(e),
            }
        }
        if trashed > 0 {
            self.folder_sizes.invalidate();
            self.status_line = if let Some(err) = last_err {
                format!("Moved {} item(s) to Recycle Bin (warning: {})", trashed, err)
            } else {
                format!("Moved {} item(s) to Recycle Bin.", trashed)
            };
            self.refresh_stats();
            self.mark_all_tabs_dirty();
            self.refresh_active_tab();
            if let Some(ref db) = self.db {
                if let Ok(groups) =
                    load_duplicate_groups(
                    db,
                    (self.config.duplicate_min_kb * 1024) as i64,
                    &self.config.duplicate_excluded_folders,
                )
                {
                    self.duplicate_groups = groups;
                }
            }
        } else if let Some(err) = last_err {
            self.status_line = err;
        }
    }

    fn execute_permanent_delete(&mut self, paths: &[String]) {
        let mut deleted = 0usize;
        let mut last_err: Option<String> = None;
        for p in paths {
            match permanent_delete(Path::new(p)) {
                Ok(()) => {
                    deleted += 1;
                    if let Some(ref db) = self.db {
                        let _ = db.delete_by_path(p);
                    }
                    if let Some(parent) = parent_of_path(p) {
                        self.invalidate_tree_cache_for(&parent);
                    }
                }
                Err(e) => last_err = Some(e),
            }
        }
        if deleted > 0 {
            self.folder_sizes.invalidate();
            self.status_line = format!("Permanently deleted {} item(s).", deleted);
            self.refresh_stats();
            self.mark_all_tabs_dirty();
            self.refresh_active_tab();
        } else if let Some(err) = last_err {
            self.status_line = err;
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

    fn selected_records(&self) -> Vec<FileRecord> {
        let tab = &self.search_tabs[self.active_search_tab];
        tab.results
            .iter()
            .filter(|r| tab.selected_paths.contains(&r.path))
            .cloned()
            .collect()
    }

    fn selected_paths_ordered(&self) -> Vec<String> {
        self.selected_records().into_iter().map(|r| r.path).collect()
    }

    fn handle_item_actions(&mut self, ctx: &Context, actions: Vec<ItemAction>) {
        for action in actions {
            match action {
                ItemAction::Select {
                    idx,
                    rec,
                    ctrl,
                    shift,
                } => {
                    let tab = &mut self.search_tabs[self.active_search_tab];
                    if shift {
                        let anchor = tab.selection_anchor.unwrap_or(idx);
                        let (lo, hi) = if anchor <= idx {
                            (anchor, idx)
                        } else {
                            (idx, anchor)
                        };
                        if !ctrl {
                            tab.selected_paths.clear();
                        }
                        for i in lo..=hi {
                            if let Some(item) = tab.results.get(i) {
                                tab.selected_paths.insert(item.path.clone());
                            }
                        }
                        tab.primary_selected = Some(rec.path.clone());
                    } else if ctrl {
                        if tab.selected_paths.contains(&rec.path) {
                            tab.selected_paths.remove(&rec.path);
                            if tab.primary_selected.as_deref() == Some(rec.path.as_str()) {
                                tab.primary_selected = tab.selected_paths.iter().next().cloned();
                            }
                        } else {
                            tab.selected_paths.insert(rec.path.clone());
                            tab.primary_selected = Some(rec.path.clone());
                        }
                        tab.selection_anchor = Some(idx);
                    } else {
                        tab.selected_paths.clear();
                        tab.selected_paths.insert(rec.path.clone());
                        tab.primary_selected = Some(rec.path.clone());
                        tab.selection_anchor = Some(idx);
                    }
                    if rec.category == "video" && rec.thumb_path.is_none() {
                        self.request_video_probe(&rec);
                    }
                }
                ItemAction::ToggleCheck { idx, rec } => {
                    let tab = &mut self.search_tabs[self.active_search_tab];
                    if tab.selected_paths.contains(&rec.path) {
                        tab.selected_paths.remove(&rec.path);
                        if tab.primary_selected.as_deref() == Some(rec.path.as_str()) {
                            tab.primary_selected = tab.selected_paths.iter().next().cloned();
                        }
                    } else {
                        tab.selected_paths.insert(rec.path.clone());
                        tab.primary_selected = Some(rec.path.clone());
                    }
                    tab.selection_anchor = Some(idx);
                }
                ItemAction::Open(rec) => {
                    if rec.is_dir {
                        self.navigate_active_tab(TabLocation::Folder(rec.path), true);
                    } else if let Err(e) = open_file(&rec.path) {
                        self.status_line = e;
                    }
                }
                ItemAction::OpenWith(path) => {
                    if let Err(e) = open_with_dialog(&path) {
                        self.status_line = e;
                    }
                }
                ItemAction::OpenFolderInCurrentTab(folder) => {
                    self.navigate_active_tab(
                        TabLocation::Folder(normalize_windows_path(&folder)),
                        true,
                    );
                }
                ItemAction::OpenFolderInNewTab(folder) => {
                    self.open_new_explorer_tab(TabLocation::Folder(normalize_windows_path(
                        &folder,
                    )));
                }
                ItemAction::RevealInExplorer(path) => {
                    if let Err(e) = reveal_in_folder(&path) {
                        self.status_line = e;
                    }
                }
                ItemAction::ExcludeFromDuplicates(folder) => self.exclude_from_duplicates(&folder),
                ItemAction::WindowsMenu(paths) => self.show_windows_menu(paths),
                ItemAction::CopyText(text, label) => {
                    ctx.copy_text(text);
                    self.status_line = format!("Copied {} to clipboard.", label);
                }
                ItemAction::CopyFiles(paths) => {
                    if !paths.is_empty() {
                        let result = set_clipboard_files(&paths, false);
                        self.clipboard_paths = paths;
                        self.clipboard_is_cut = false;
                        self.status_line = match result {
                            Ok(()) => format!(
                                "Copied {} item(s) to clipboard.",
                                self.clipboard_paths.len()
                            ),
                            Err(e) => e,
                        };
                    }
                }
                ItemAction::CutFiles(paths) => {
                    if !paths.is_empty() {
                        let result = set_clipboard_files(&paths, true);
                        self.clipboard_paths = paths;
                        self.clipboard_is_cut = result.is_ok();
                        self.status_line = match result {
                            Ok(()) => format!(
                                "Cut {} item(s) — ready to move.",
                                self.clipboard_paths.len()
                            ),
                            Err(e) => e,
                        };
                    }
                }
                ItemAction::PasteInto(dest_dir) => {
                    // The Windows clipboard is the truth: it may have changed since Hanap's last copy.
                    let sources = get_clipboard_files();
                    let is_cut = clipboard_prefers_move();
                    if is_cut {
                        self.clipboard_paths = sources.clone();
                        self.clipboard_is_cut = true;
                    }
                    if sources.is_empty() {
                        self.status_line = "Clipboard has no files to paste.".to_string();
                    } else {
                        self.start_transfer(sources, dest_dir, is_cut);
                    }
                }
                ItemAction::CompressZip(paths) => {
                    if let Some(first) = paths.first() {
                        let dest_dir = Path::new(first)
                            .parent()
                            .unwrap_or_else(|| Path::new("."))
                            .to_path_buf();
                        self.status_line = "Compressing to ZIP...".to_string();
                        compress_to_zip_in_background(paths, dest_dir, self.bg_tx.clone());
                    }
                }
                ItemAction::ExtractZip(zip_path) => {
                    self.status_line = "Extracting ZIP archive...".to_string();
                    extract_zip_in_background(zip_path, self.bg_tx.clone());
                }
                ItemAction::CreateShortcut(target_path) => {
                    let dest_dir = self.search_tabs[self.active_search_tab]
                        .current_folder()
                        .map(std::path::PathBuf::from)
                        .unwrap_or_else(|| {
                            Path::new(&target_path)
                                .parent()
                                .unwrap_or_else(|| Path::new("."))
                                .to_path_buf()
                        });
                    match create_shortcut_in_dir(&target_path, &dest_dir) {
                        Ok(lnk) => {
                            self.status_line = format!("Created shortcut: {}", lnk.display());
                            self.refresh_active_tab();
                        }
                        Err(e) => self.status_line = e,
                    }
                }
                ItemAction::BeginRename(rec) => {
                    self.inline_rename = Some((rec.path.clone(), rec.name.clone()));
                    self.inline_rename_focus = true;
                }
                ItemAction::PinFolder(folder) => {
                    let norm = normalize_windows_path(&folder);
                    if !self
                        .config
                        .pinned_folders
                        .iter()
                        .any(|p| p.eq_ignore_ascii_case(&norm))
                    {
                        self.config.pinned_folders.push(norm.clone());
                        let _ = self.config.save();
                        self.status_line = format!("Pinned '{}' to Quick Access.", norm);
                    }
                }
                ItemAction::UnpinFolder(folder) => {
                    self.config
                        .pinned_folders
                        .retain(|p| !p.eq_ignore_ascii_case(&folder));
                    let _ = self.config.save();
                    self.status_line = format!("Unpinned '{}' from Quick Access.", folder);
                }
                ItemAction::RefreshVideoFrame(rec) => {
                    if let Some(ref tp) = rec.thumb_path {
                        let _ = std::fs::remove_file(tp);
                        self.textures.remove(tp);
                        self.failed_textures.remove(tp);
                    }
                    self.request_video_probe(&rec);
                }
                ItemAction::Trash(paths) => {
                    self.trash_paths(&paths);
                }
                ItemAction::RequestPermanentDelete(paths) => {
                    if !paths.is_empty() {
                        self.confirm_perm_delete = Some(paths);
                    }
                }
                ItemAction::OpenProperties(path) => {
                    if let Err(e) = open_properties_dialog(&path) {
                        self.status_line = e;
                    }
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

    fn start_transfer(&mut self, sources: Vec<String>, dest_dir: String, is_cut: bool) {
        if sources.is_empty() {
            return;
        }
        let dest_norm = normalize_windows_path(&dest_dir);
        let conflicts = detect_transfer_conflicts(&sources, Path::new(&dest_norm), is_cut);
        if !conflicts.is_empty() {
            self.transfer_conflict = Some(PendingTransferConflict {
                sources,
                dest_dir: dest_norm,
                is_cut,
                conflicts,
                current_idx: 0,
                resolutions: HashMap::new(),
                apply_all: false,
            });
            return;
        }
        self.transfer_cancel.store(false, AtomicOrdering::Relaxed);
        run_file_transfer_in_background(
            sources,
            std::path::PathBuf::from(&dest_norm),
            is_cut,
            HashMap::new(),
            self.transfer_cancel.clone(),
            self.config.db_path(),
            self.bg_tx.clone(),
        );
    }

    fn commit_inline_rename(&mut self, old_path: &str, new_name: &str, record_undo: bool) {
        let trimmed = new_name.trim();
        let old_file_name = Path::new(old_path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        if trimmed.is_empty() || trimmed == old_file_name {
            return;
        }
        match rename_entry(Path::new(old_path), trimmed) {
            Ok(new_path_buf) => {
                let new_path = normalize_windows_path(&new_path_buf.to_string_lossy());
                let final_name = new_path_buf
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(trimmed)
                    .to_string();
                let is_dir = new_path_buf.is_dir();
                let new_ext = if is_dir {
                    String::new()
                } else {
                    new_path_buf
                        .extension()
                        .map(|e| e.to_string_lossy().to_ascii_lowercase())
                        .unwrap_or_default()
                };
                let new_cat = classify_extension(&new_ext, is_dir).to_string();
                if let Some(ref mut db) = self.db {
                    let _ = db.rename_path(old_path, &new_path, &final_name, &new_ext, &new_cat);
                }
                self.folder_sizes.invalidate();
                if let Some(parent) = parent_of_path(old_path) {
                    self.invalidate_tree_cache_for(&parent);
                }
                if record_undo {
                    self.undo_stack.push(UndoOp::Rename {
                        old_path: old_path.to_string(),
                        new_path: new_path.clone(),
                    });
                    self.redo_stack.clear();
                }
                self.mark_all_tabs_dirty();
                self.refresh_active_tab();
                let tab = &mut self.search_tabs[self.active_search_tab];
                tab.selected_paths.clear();
                tab.selected_paths.insert(new_path.clone());
                tab.primary_selected = Some(new_path);
                self.status_line = format!("Renamed to '{}'", final_name);
            }
            Err(e) => {
                self.status_line = e;
            }
        }
    }

    fn perform_undo(&mut self) {
        let Some(op) = self.undo_stack.pop() else {
            self.status_line = "Nothing to undo.".to_string();
            return;
        };
        match op {
            UndoOp::Rename { old_path, new_path } => {
                let orig_name = Path::new(&old_path)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_string();
                if !orig_name.is_empty() && Path::new(&new_path).exists() {
                    self.commit_inline_rename(&new_path, &orig_name, false);
                    self.redo_stack.push(UndoOp::Rename { old_path, new_path });
                }
            }
            UndoOp::Move { pairs } => {
                let mut undone_pairs = Vec::new();
                for (orig_path, moved_path) in &pairs {
                    let mp = Path::new(moved_path);
                    let op = Path::new(orig_path);
                    if mp.exists() && !op.exists() {
                        if let Some(orig_parent) = op.parent() {
                            if orig_parent.exists() && std::fs::rename(mp, op).is_ok() {
                                undone_pairs.push((orig_path.clone(), moved_path.clone()));
                            }
                        }
                    }
                }
                if !undone_pairs.is_empty() {
                    self.redo_stack.push(UndoOp::Move { pairs: undone_pairs });
                    self.tree_children_cache.clear();
                    self.mark_all_tabs_dirty();
                    self.refresh_active_tab();
                    self.status_line = "Undid file move.".to_string();
                }
            }
            UndoOp::NewFolder { path } => {
                if Path::new(&path).exists() {
                    self.trash_paths(&[path.clone()]);
                    self.redo_stack.push(UndoOp::NewFolder { path });
                    self.status_line = "Undid new folder.".to_string();
                }
            }
        }
    }

    fn perform_redo(&mut self) {
        let Some(op) = self.redo_stack.pop() else {
            self.status_line = "Nothing to redo.".to_string();
            return;
        };
        match op {
            UndoOp::Rename { old_path, new_path } => {
                let target_name = Path::new(&new_path)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_string();
                if !target_name.is_empty() && Path::new(&old_path).exists() {
                    self.commit_inline_rename(&old_path, &target_name, false);
                    self.undo_stack.push(UndoOp::Rename { old_path, new_path });
                }
            }
            UndoOp::Move { pairs } => {
                let mut redone = Vec::new();
                for (orig_path, moved_path) in &pairs {
                    let op = Path::new(orig_path);
                    let mp = Path::new(moved_path);
                    if op.exists() && !mp.exists() && std::fs::rename(op, mp).is_ok() {
                        redone.push((orig_path.clone(), moved_path.clone()));
                    }
                }
                if !redone.is_empty() {
                    self.undo_stack.push(UndoOp::Move { pairs: redone });
                    self.tree_children_cache.clear();
                    self.mark_all_tabs_dirty();
                    self.refresh_active_tab();
                    self.status_line = "Redid file move.".to_string();
                }
            }
            UndoOp::NewFolder { path } => {
                if !Path::new(&path).exists() && std::fs::create_dir_all(&path).is_ok() {
                    self.undo_stack.push(UndoOp::NewFolder { path });
                    self.tree_children_cache.clear();
                    self.mark_all_tabs_dirty();
                    self.refresh_active_tab();
                    self.status_line = "Redid new folder.".to_string();
                }
            }
        }
    }

    fn create_folder_in_active_dir(&mut self) {
        let Some(dir) = self.search_tabs[self.active_search_tab]
            .current_folder()
            .map(|s| s.to_string())
        else {
            self.status_line = "Open a folder first to create a new folder.".to_string();
            return;
        };
        match create_new_folder(Path::new(&dir)) {
            Ok(new_path) => {
                let norm = normalize_windows_path(&new_path.to_string_lossy());
                let name = new_path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("New folder")
                    .to_string();
                self.undo_stack.push(UndoOp::NewFolder { path: norm.clone() });
                self.redo_stack.clear();
                self.invalidate_tree_cache_for(&dir);
                self.refresh_active_tab();
                let tab = &mut self.search_tabs[self.active_search_tab];
                tab.selected_paths.clear();
                tab.selected_paths.insert(norm.clone());
                tab.primary_selected = Some(norm.clone());
                tab.scroll_to_selected = true;
                self.inline_rename = Some((norm, name));
                self.inline_rename_focus = true;
            }
            Err(e) => self.status_line = e,
        }
    }

    fn create_text_file_in_active_dir(&mut self) {
        let Some(dir) = self.search_tabs[self.active_search_tab]
            .current_folder()
            .map(|s| s.to_string())
        else {
            return;
        };
        match create_new_text_file(Path::new(&dir)) {
            Ok(new_path) => {
                let norm = normalize_windows_path(&new_path.to_string_lossy());
                let name = new_path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("New Text Document.txt")
                    .to_string();
                self.refresh_active_tab();
                let tab = &mut self.search_tabs[self.active_search_tab];
                tab.selected_paths.clear();
                tab.selected_paths.insert(norm.clone());
                tab.primary_selected = Some(norm.clone());
                tab.scroll_to_selected = true;
                self.inline_rename = Some((norm, name));
                self.inline_rename_focus = true;
            }
            Err(e) => self.status_line = e,
        }
    }
}

impl eframe::App for HanapApp {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        self.process_bg_events(ctx);
        self.track_paste_key(ctx);
        self.confirm_text_copy(ctx);

        if self.search_tabs[self.active_search_tab].dirty {
            self.refresh_active_tab();
        }

        self.frame_item_rects.clear();
        if self.dragging_paths.is_some() {
            self.drop_target_folder = None;
        }

        let modal_open = self.transfer_conflict.is_some()
            || self.confirm_perm_delete.is_some()
            || self.show_choose_details;

        // Global app keyboard shortcuts (Windows Explorer style)
        if !modal_open {
            if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::F)) {
                self.active_tab = ActiveTab::Explorer;
                self.focus_search_once = true;
            }
            if ctx.input(|i| i.key_pressed(egui::Key::F1)) {
                self.active_tab = ActiveTab::Guide;
            }
            if ctx.input(|i| {
                (i.modifiers.command && i.key_pressed(egui::Key::L))
                    || (i.modifiers.alt && i.key_pressed(egui::Key::D))
            }) {
                self.active_tab = ActiveTab::Explorer;
                let tab = &mut self.search_tabs[self.active_search_tab];
                tab.address_input = match &tab.location {
                    TabLocation::ThisPc => "This PC".to_string(),
                    TabLocation::AllIndexed => "All Indexed".to_string(),
                    TabLocation::Folder(p) => p.clone(),
                };
                tab.address_editing = true;
                self.focus_address_once = true;
            }
            if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::T)) {
                let loc = self.search_tabs[self.active_search_tab].location.clone();
                self.open_new_explorer_tab(loc);
            }
            if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::W))
                && self.active_tab == ActiveTab::Explorer
                && self.search_tabs.len() > 1
            {
                let idx = self.active_search_tab;
                self.close_explorer_tab(idx);
            }
            if ctx.input(|i| i.modifiers.alt && i.key_pressed(egui::Key::P)) {
                self.config.show_preview_pane = !self.config.show_preview_pane;
                let _ = self.config.save();
            }
            if ctx.input(|i| i.key_pressed(egui::Key::F5)) && self.active_tab == ActiveTab::Explorer
            {
                self.system_drives = list_system_drives();
                self.tree_children_cache.clear();
                self.folder_sizes.invalidate();
                self.refresh_active_tab();
                self.status_line = "Refreshed.".to_string();
            }
            // Ctrl+Shift+1..8 switches between all 8 Explorer views
            if self.active_tab == ActiveTab::Explorer && !ctx.wants_keyboard_input() {
                let num_keys = [
                    egui::Key::Num1,
                    egui::Key::Num2,
                    egui::Key::Num3,
                    egui::Key::Num4,
                    egui::Key::Num5,
                    egui::Key::Num6,
                    egui::Key::Num7,
                    egui::Key::Num8,
                ];
                for (i, &key) in num_keys.iter().enumerate() {
                    if ctx.input(|inp| {
                        inp.modifiers.command && inp.modifiers.shift && inp.key_pressed(key)
                    }) {
                        self.config.view_mode = ViewMode::ALL[i];
                        let _ = self.config.save();
                        break;
                    }
                }
            }
        }

        // Ctrl + Mouse Wheel zooms thumbnails just like Windows Explorer
        if self.active_tab == ActiveTab::Explorer && !modal_open {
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

        // Window title follows the folder being browsed.
        {
            let (n, p) = self.header_location();
            let title = if p.is_empty() { format!("{} - Hanap {}", n, env!("CARGO_PKG_VERSION")) } else { format!("{} - Hanap {}", p, env!("CARGO_PKG_VERSION")) };
            let id = egui::Id::new("hanap_last_title");
            let last: Option<String> = ctx.data(|d| d.get_temp(id));
            if last.as_deref() != Some(title.as_str()) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
                ctx.data_mut(|d| d.insert_temp(id, title));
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
                    let (hdr_name, hdr_path) = self.header_location();
                    let name_resp = ui.label(theme::semibold(hdr_name.clone(), 18.0).color(theme::ACCENT));
                    if !hdr_path.is_empty() {
                        crate::ui_icons::copy_menu(&name_resp, &[("folder path", &hdr_path)]);
                    }
                    name_resp
                        .on_hover_text(if hdr_path.is_empty() { hdr_name.as_str() } else { hdr_path.as_str() });
                    if !hdr_path.is_empty() {
                        let path_resp = ui.label(
                            RichText::new(truncate_str(&hdr_path, 60))
                                .small()
                                .color(theme::TEXT_MUTED),
                        );
                        crate::ui_icons::copy_menu(&path_resp, &[("folder path", &hdr_path)]);
                    }
                    ui.separator();

                    ui.selectable_value(&mut self.active_tab, ActiveTab::Explorer, "📁 Seeker");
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
                    ui.selectable_value(&mut self.active_tab, ActiveTab::Guide, "📖 Guide")
                        .on_hover_text("Guide (F1)");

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

        // Bottom Status Bar (Windows Explorer style item + selection summary + quick view toggles)
        egui::TopBottomPanel::bottom("bottom_status")
            .frame(
                egui::Frame::none()
                    .fill(theme::BG_PANEL)
                    .inner_margin(egui::Margin::symmetric(12.0, 5.0))
                    .stroke(egui::Stroke::new(1.0_f32, theme::BORDER_SUBTLE)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if self.active_tab == ActiveTab::Explorer {
                        let tab = &self.search_tabs[self.active_search_tab];
                        let item_count = if tab.location == TabLocation::ThisPc && !tab.is_searching()
                        {
                            self.system_drives.len() + self.known_folders.len()
                        } else {
                            tab.results.len()
                        };
                        let sel_count = tab.selected_paths.len();
                        let sel_bytes: i64 = tab
                            .results
                            .iter()
                            .filter(|r| !r.is_dir && tab.selected_paths.contains(&r.path))
                            .map(|r| r.size_bytes)
                            .sum();
                        let summary = if sel_count > 0 {
                            if sel_bytes > 0 {
                                format!(
                                    "{} items  |  {} selected ({})",
                                    item_count,
                                    sel_count,
                                    format_bytes(sel_bytes)
                                )
                            } else {
                                format!("{} items  |  {} selected", item_count, sel_count)
                            }
                        } else {
                            format!("{} items", item_count)
                        };
                        ui.label(RichText::new(summary).small().color(theme::TEXT_SECONDARY));
                        ui.separator();
                    }

                    let status_resp = ui.label(
                        RichText::new(&self.status_line)
                            .small()
                            .color(theme::TEXT_SECONDARY),
                    );
                    crate::ui_icons::copy_menu(&status_resp, &[("message", &self.status_line)]);

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if self.active_tab == ActiveTab::Explorer {
                            let mut changed = false;
                            if ui
                                .selectable_label(
                                    self.config.view_mode == ViewMode::LargeIcons,
                                    "⊞",
                                )
                                .on_hover_text("Large Icons")
                                .clicked()
                            {
                                self.config.view_mode = ViewMode::LargeIcons;
                                changed = true;
                            }
                            if ui
                                .selectable_label(self.config.view_mode == ViewMode::Details, "☰")
                                .on_hover_text("Details")
                                .clicked()
                            {
                                self.config.view_mode = ViewMode::Details;
                                changed = true;
                            }
                            if changed {
                                let _ = self.config.save();
                            }
                        }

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
                            // Same spot as Generate: Pause / Resume, then Stop beside it.
                            let paused = self.video_batch_pause.load(AtomicOrdering::Relaxed);
                            let label = if paused {
                                "▶ Resume preview scan"
                            } else {
                                "⏸ Pause preview scan"
                            };
                            if ui.small_button(label).clicked() {
                                self.video_batch_pause.store(!paused, AtomicOrdering::Relaxed);
                                self.status_line = if paused {
                                    "Preview scan resumed.".to_string()
                                } else {
                                    "Preview scan paused. Previews made so far are kept.".to_string()
                                };
                            }
                            if ui
                                .small_button("⏹ Stop preview scan")
                                .on_hover_text("Stop and keep the previews made so far")
                                .clicked()
                            {
                                self.video_batch_cancel.store(true, AtomicOrdering::Relaxed);
                                self.video_batch_pause.store(false, AtomicOrdering::Relaxed);
                                self.video_batch_running = false;
                                self.status_line =
                                    "Preview scan stopped. Previews made so far are kept.".to_string();
                            }
                            ui.separator();
                            self.ui_preview_speed_picker(ui);
                        }
                    });
                });
            });

        // Main Content Area
        match self.active_tab {
            ActiveTab::Explorer => self.ui_explorer_tab(ctx),
            ActiveTab::Duplicates => self.ui_duplicates_tab(ctx),
            ActiveTab::SqlPlayground => self.ui_sql_tab(ctx),
            ActiveTab::DrivesAndSettings => self.ui_settings_tab(ctx),
            ActiveTab::Guide => {
                egui::CentralPanel::default().show(ctx, |ui| crate::guide::show(ui));
            }
        }

        // External file drop from Windows into active folder
        if self.active_tab == ActiveTab::Explorer && !modal_open {
            let dropped: Vec<String> = ctx.input(|i| {
                i.raw
                    .dropped_files
                    .iter()
                    .filter_map(|f| f.path.as_ref().map(|p| p.to_string_lossy().to_string()))
                    .collect()
            });
            if !dropped.is_empty() {
                if let Some(dir) = self.search_tabs[self.active_search_tab]
                    .current_folder()
                    .map(|s| s.to_string())
                {
                    self.start_transfer(dropped, dir, false);
                }
            } else if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
                if let Some(dir) = self.search_tabs[self.active_search_tab].current_folder() {
                    let painter = ctx.layer_painter(egui::LayerId::new(
                        egui::Order::Foreground,
                        egui::Id::new("ext_drop_hint"),
                    ));
                    if let Some(pos) = ctx.pointer_latest_pos() {
                        let text = format!("📥 Drop to copy into {}", dir);
                        let rect = egui::Rect::from_min_size(
                            pos + Vec2::new(14.0, 14.0),
                            Vec2::new(280.0, 28.0),
                        );
                        painter.rect_filled(rect, 0.0, theme::BG_SELECTED);
                        painter.rect_stroke(
                            rect,
                            0.0,
                            egui::Stroke::new(1.0_f32, theme::ACCENT),
                        );
                        painter.text(
                            rect.center(),
                            egui::Align2::CENTER_CENTER,
                            text,
                            egui::FontId::proportional(13.0),
                            Color32::WHITE,
                        );
                    }
                }
            }
        }

        // Internal drag-and-drop floating pill & release handling
        if let Some(dragged) = self.dragging_paths.clone() {
            let primary_down = ctx.input(|i| i.pointer.primary_down());
            let ctrl_held = ctx.input(|i| i.modifiers.ctrl);
            if primary_down {
                if let Some(pos) = ctx.pointer_latest_pos() {
                    let label = if let Some(ref dest) = self.drop_target_folder {
                        let cross_drive = dragged.first().is_some_and(|s| {
                            !extract_drive_label(Path::new(s))
                                .eq_ignore_ascii_case(&extract_drive_label(Path::new(dest)))
                        });
                        let verb = if ctrl_held || cross_drive {
                            "Copy"
                        } else {
                            "Move"
                        };
                        let dest_name = Path::new(dest)
                            .file_name()
                            .and_then(|s| s.to_str())
                            .filter(|s| !s.is_empty())
                            .unwrap_or(dest.as_str());
                        format!("{} {} item(s) → {}", verb, dragged.len(), dest_name)
                    } else {
                        format!("Dragging {} item(s)...", dragged.len())
                    };
                    let painter = ctx.layer_painter(egui::LayerId::new(
                        egui::Order::Foreground,
                        egui::Id::new("internal_drag_pill"),
                    ));
                    let rect = egui::Rect::from_min_size(
                        pos + Vec2::new(14.0, 14.0),
                        Vec2::new((label.len() as f32 * 7.5 + 24.0).max(140.0), 26.0),
                    );
                    painter.rect_filled(rect, 0.0, theme::BG_SELECTED);
                    painter.rect_stroke(
                        rect,
                        0.0,
                        egui::Stroke::new(1.0_f32, theme::BORDER_ACTIVE),
                    );
                    painter.text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        label,
                        egui::FontId::proportional(12.5),
                        Color32::WHITE,
                    );
                }
            } else {
                if let Some(dest) = self.drop_target_folder.take() {
                    let cross_drive = dragged.first().is_some_and(|s| {
                        !extract_drive_label(Path::new(s))
                            .eq_ignore_ascii_case(&extract_drive_label(Path::new(&dest)))
                    });
                    let is_cut = !(ctrl_held || cross_drive);
                    self.start_transfer(dragged, dest, is_cut);
                }
                self.dragging_paths = None;
                self.drop_target_folder = None;
            }
        }

        // Paint lightweight seasonal flourish on top (non-interactive, 0% CPU when Off)
        self.flourish.paint(ctx, self.config.flourish_mode);

        // Modals
        if self.show_choose_details {
            self.ui_choose_details_dialog(ctx);
        }
        if self.transfer_conflict.is_some() {
            self.ui_transfer_conflict_modal(ctx);
        }
        if self.active_transfer.is_some() {
            self.ui_transfer_progress_window(ctx);
        }
        if self.confirm_perm_delete.is_some() {
            self.ui_confirm_permanent_delete_modal(ctx);
        }

        if let Some(note) = self.folder_sizes.end_frame() {
            self.status_line = note;
        }
    }
}

impl HanapApp {
    fn ui_explorer_tab(&mut self, ctx: &Context) {
        let modal_open = self.transfer_conflict.is_some()
            || self.confirm_perm_delete.is_some()
            || self.show_choose_details;

        if !modal_open && self.inline_rename.is_none() {
            self.handle_explorer_shortcuts(ctx);
        }

        // Left Navigation Pane (Quick Access + This PC Drive/Folder Tree)
        // The left panel also carries the Preview, so it stays when either is on.
        if self.config.show_nav_pane || self.config.show_preview_pane {
            egui::SidePanel::left("explorer_nav_pane")
                .resizable(true)
                .default_width(300.0)
                .min_width(200.0)
                .max_width(520.0)
                .show(ctx, |ui| {
                    self.ui_nav_pane(ui);
                });
        }

        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(theme::BG_BASE)
                    .inner_margin(egui::Margin::symmetric(10.0, 6.0)),
            )
            .show(ctx, |ui| {
                self.ui_explorer_top_chrome(ui);

                ui.separator();

            let (show_this_pc, is_offline, is_live, results_empty, is_all_indexed, is_searching) = {
                let tab = &self.search_tabs[self.active_search_tab];
                (
                    tab.location == TabLocation::ThisPc && !tab.is_searching(),
                    tab.is_offline_archive,
                    tab.is_live_searching,
                    tab.results.is_empty(),
                    tab.location == TabLocation::AllIndexed,
                    tab.is_searching(),
                )
            };

            if show_this_pc {
                self.ui_this_pc_view(ui);
                return;
            }

            if is_offline {
                ui.horizontal(|ui| {
                    ui.colored_label(
                        theme::WARNING,
                        "📦 Archive drive offline — browsing cached SQLite index",
                    );
                });
                ui.add_space(2.0);
            }

            if is_live {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(
                        RichText::new("Searching folder on disk...")
                            .color(theme::ACCENT_SOFT),
                    );
                });
                return;
            }

            if results_empty {
                // Attach background context menu even in an empty folder!
                let pane_rect = ui.available_rect_before_wrap();
                let bg_resp = ui.interact(
                    pane_rect,
                    ui.id().with("empty_folder_bg"),
                    egui::Sense::click(),
                );
                self.attach_background_context_menu(&bg_resp);

                ui.vertical_centered(|ui| {
                    ui.add_space(50.0);
                    if is_all_indexed && self.total_files == 0 {
                        ui.heading("No files indexed yet");
                        ui.add_space(6.0);
                        ui.label("Go to Drives & Settings to index drives for instant global search.");
                        ui.add_space(8.0);
                        if ui.button("Open Drives & Settings").clicked() {
                            self.active_tab = ActiveTab::DrivesAndSettings;
                        }
                    } else if is_searching {
                        ui.label("No matching files found.");
                    } else {
                        ui.label(RichText::new("This folder is empty.").color(theme::TEXT_MUTED));
                    }
                });
                return;
            }

            // Dispatch to all 8 Windows Explorer view modes (each wires its own empty-space context menu)
            match self.config.view_mode {
                ViewMode::Details => self.ui_details_view(ctx, ui),
                ViewMode::List => self.ui_compact_list_view(ctx, ui),
                ViewMode::Tiles => self.ui_tiles_view(ctx, ui),
                ViewMode::Content => self.ui_content_view(ctx, ui),
                ViewMode::ExtraLargeIcons
                | ViewMode::LargeIcons
                | ViewMode::MediumIcons
                | ViewMode::SmallIcons => self.ui_icon_grid_view(ctx, ui),
            }
        });
    }

    fn handle_explorer_shortcuts(&mut self, ctx: &Context) {
        let text_editing = ctx.wants_keyboard_input();

        // Mouse Back/Forward buttons work even when hovering anywhere
        let mouse_back = ctx.input(|i| i.pointer.button_pressed(egui::PointerButton::Extra1));
        let mouse_fwd = ctx.input(|i| i.pointer.button_pressed(egui::PointerButton::Extra2));
        if mouse_back {
            self.go_back();
            return;
        }
        if mouse_fwd {
            self.go_forward();
            return;
        }

        if text_editing {
            return;
        }

        let alt_left = ctx.input(|i| i.modifiers.alt && i.key_pressed(egui::Key::ArrowLeft));
        let alt_right = ctx.input(|i| i.modifiers.alt && i.key_pressed(egui::Key::ArrowRight));
        let alt_up = ctx.input(|i| i.modifiers.alt && i.key_pressed(egui::Key::ArrowUp));
        let backspace = ctx.input(|i| i.key_pressed(egui::Key::Backspace));

        if alt_left {
            self.go_back();
            return;
        }
        if alt_right {
            self.go_forward();
            return;
        }
        if backspace {
            if !self.search_tabs[self.active_search_tab].back_stack.is_empty() {
                self.go_back();
            } else {
                self.go_up();
            }
            return;
        }
        if alt_up {
            self.go_up();
            return;
        }

        let ctrl_z = ctx.input(|i| i.modifiers.command && !i.modifiers.shift && i.key_pressed(egui::Key::Z));
        let ctrl_y = ctx.input(|i| {
            i.modifiers.command
                && (i.key_pressed(egui::Key::Y) || (i.modifiers.shift && i.key_pressed(egui::Key::Z)))
        });
        if ctrl_z {
            self.perform_undo();
            return;
        }
        if ctrl_y {
            self.perform_redo();
            return;
        }

        let ctrl_shift_n =
            ctx.input(|i| i.modifiers.command && i.modifiers.shift && i.key_pressed(egui::Key::N));
        if ctrl_shift_n {
            self.create_folder_in_active_dir();
            return;
        }

        let ctrl_a = ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::A));
        if ctrl_a {
            self.select_all_active();
            return;
        }
        let ctrl_i = ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::I));
        if ctrl_i {
            self.invert_selection_active();
            return;
        }
        if !text_editing
            && !self.search_tabs[self.active_search_tab].selected_paths.is_empty()
            && ctx.input(|i| i.key_pressed(egui::Key::Escape))
        {
            self.select_none_active();
            return;
        }

        // The UI library turns Ctrl+C / Ctrl+X (and Shift+Del) into Copy / Cut events and never
        // reports the key press, so listen for those events instead of the keys.
        let (copy_event, cut_event, shift, command) = ctx.input(|i| {
            (
                i.events.iter().any(|e| matches!(e, egui::Event::Copy)),
                i.events.iter().any(|e| matches!(e, egui::Event::Cut)),
                i.modifiers.shift,
                i.modifiers.command,
            )
        });
        let shift_del_event = cut_event && shift && !command;

        if self.paste_key_pressed {
            if let Some(dir) = self.search_tabs[self.active_search_tab]
                .current_folder()
                .map(|s| s.to_string())
            {
                self.handle_item_actions(ctx, vec![ItemAction::PasteInto(dir)]);
            }
            return;
        }

        if copy_event {
            let paths = self.selected_paths_ordered();
            if !paths.is_empty() {
                self.handle_item_actions(ctx, vec![ItemAction::CopyFiles(paths)]);
            }
            return;
        }
        if cut_event && !shift_del_event {
            let paths = self.selected_paths_ordered();
            if !paths.is_empty() {
                self.handle_item_actions(ctx, vec![ItemAction::CutFiles(paths)]);
            }
            return;
        }

        let f2 = ctx.input(|i| i.key_pressed(egui::Key::F2));
        if f2 {
            let tab = &self.search_tabs[self.active_search_tab];
            if let Some(ref primary) = tab.primary_selected {
                if let Some(rec) = tab.results.iter().find(|r| &r.path == primary).cloned() {
                    self.handle_item_actions(ctx, vec![ItemAction::BeginRename(rec)]);
                }
            }
            return;
        }

        let alt_enter = ctx.input(|i| i.modifiers.alt && i.key_pressed(egui::Key::Enter));
        if alt_enter {
            let tab = &self.search_tabs[self.active_search_tab];
            if let Some(target) = tab
                .primary_selected
                .clone()
                .or_else(|| tab.current_folder().map(|s| s.to_string()))
            {
                self.handle_item_actions(ctx, vec![ItemAction::OpenProperties(target)]);
            }
            return;
        }

        let shift_del = shift_del_event
            || ctx.input(|i| i.modifiers.shift && i.key_pressed(egui::Key::Delete));
        let plain_del = ctx.input(|i| !i.modifiers.shift && i.key_pressed(egui::Key::Delete));
        if shift_del {
            let paths = self.selected_paths_ordered();
            if !paths.is_empty() {
                self.handle_item_actions(ctx, vec![ItemAction::RequestPermanentDelete(paths)]);
            }
            return;
        }
        if plain_del {
            let paths = self.selected_paths_ordered();
            if !paths.is_empty() {
                self.handle_item_actions(ctx, vec![ItemAction::Trash(paths)]);
            }
            return;
        }

        // Arrow navigation & Enter
        let move_down = ctx.input(|i| !i.modifiers.alt && i.key_pressed(egui::Key::ArrowDown));
        let move_up = ctx.input(|i| !i.modifiers.alt && i.key_pressed(egui::Key::ArrowUp));
        let move_right = ctx.input(|i| !i.modifiers.alt && i.key_pressed(egui::Key::ArrowRight));
        let move_left = ctx.input(|i| !i.modifiers.alt && i.key_pressed(egui::Key::ArrowLeft));
        let press_enter = ctx.input(|i| !i.modifiers.alt && i.key_pressed(egui::Key::Enter));
        let shift_held = ctx.input(|i| i.modifiers.shift);

        let is_grid = self.config.view_mode.is_icon_grid() || self.config.view_mode == ViewMode::Tiles;
        let stride = if is_grid { self.last_grid_cols.max(1) } else { 1 };

        let tab = &self.search_tabs[self.active_search_tab];
        if tab.results.is_empty() {
            return;
        }
        let current_pos = tab
            .primary_selected
            .as_ref()
            .and_then(|p| tab.results.iter().position(|r| &r.path == p));

        let next_pos = if move_down {
            Some(match current_pos {
                Some(p) => (p + stride).min(tab.results.len() - 1),
                None => 0,
            })
        } else if move_up {
            Some(match current_pos {
                Some(p) => p.saturating_sub(stride),
                None => 0,
            })
        } else if move_right && is_grid {
            Some(match current_pos {
                Some(p) => (p + 1).min(tab.results.len() - 1),
                None => 0,
            })
        } else if move_left && is_grid {
            Some(match current_pos {
                Some(p) => p.saturating_sub(1),
                None => 0,
            })
        } else {
            None
        };

        if let Some(pos) = next_pos {
            let rec = tab.results[pos].clone();
            self.handle_item_actions(
                ctx,
                vec![ItemAction::Select {
                    idx: pos,
                    rec,
                    ctrl: false,
                    shift: shift_held,
                }],
            );
            self.search_tabs[self.active_search_tab].scroll_to_selected = true;
            return;
        } else if press_enter {
            if let Some(pos) = current_pos {
                let rec = tab.results[pos].clone();
                self.handle_item_actions(ctx, vec![ItemAction::Open(rec)]);
                return;
            }
        }

        // Type-ahead jump when typing printable characters in the file list
        let has_cmd_or_alt = ctx.input(|i| i.modifiers.command || i.modifiers.alt);
        if !has_cmd_or_alt {
            let typed: String = ctx.input(|i| {
                i.events
                    .iter()
                    .filter_map(|ev| match ev {
                        egui::Event::Text(s) => Some(s.as_str()),
                        _ => None,
                    })
                    .collect()
            });
            let clean: String = typed
                .chars()
                .filter(|c| !c.is_control())
                .collect::<String>()
                .to_ascii_lowercase();
            if !clean.is_empty() {
                let expired = self
                    .typeahead_last
                    .map(|t| t.elapsed() > Duration::from_millis(900))
                    .unwrap_or(true);
                if expired {
                    self.typeahead_buf.clear();
                }
                self.typeahead_buf.push_str(&clean);
                self.typeahead_last = Some(Instant::now());

                let tab = &self.search_tabs[self.active_search_tab];
                let start_idx = if self.typeahead_buf.chars().count() == 1 {
                    current_pos.map(|p| (p + 1) % tab.results.len()).unwrap_or(0)
                } else {
                    0
                };
                let found = (0..tab.results.len())
                    .map(|offset| (start_idx + offset) % tab.results.len())
                    .find(|&idx| {
                        tab.results[idx]
                            .name
                            .to_ascii_lowercase()
                            .starts_with(&self.typeahead_buf)
                    });
                if let Some(pos) = found {
                    let rec = tab.results[pos].clone();
                    self.handle_item_actions(
                        ctx,
                        vec![ItemAction::Select {
                            idx: pos,
                            rec,
                            ctrl: false,
                            shift: false,
                        }],
                    );
                    self.search_tabs[self.active_search_tab].scroll_to_selected = true;
                }
            }
        }
    }

    fn select_all_active(&mut self) {
        let tab = &mut self.search_tabs[self.active_search_tab];
        tab.selected_paths = tab.results.iter().map(|r| r.path.clone()).collect();
        if tab.primary_selected.is_none() {
            tab.primary_selected = tab.results.first().map(|r| r.path.clone());
        }
    }

    fn select_none_active(&mut self) {
        let tab = &mut self.search_tabs[self.active_search_tab];
        tab.selected_paths.clear();
        tab.primary_selected = None;
    }

    fn invert_selection_active(&mut self) {
        let tab = &mut self.search_tabs[self.active_search_tab];
        let flipped: Vec<String> = tab
            .results
            .iter()
            .filter(|r| !tab.selected_paths.contains(&r.path))
            .map(|r| r.path.clone())
            .collect();
        tab.primary_selected = flipped.first().cloned();
        tab.selected_paths = flipped.into_iter().collect();
    }

    /// Header text: the folder name (and full path) being browsed, not the app name.
    fn header_location(&self) -> (String, String) {
        if self.active_tab != ActiveTab::Explorer {
            let n = match self.active_tab {
                ActiveTab::Duplicates => "Duplicates",
                ActiveTab::SqlPlayground => "SQL Playground",
                ActiveTab::DrivesAndSettings => "Drives & Settings",
                ActiveTab::Guide => "Guide",
                ActiveTab::Explorer => "Seeker",
            };
            return (n.to_string(), String::new());
        }
        let tab = &self.search_tabs[self.active_search_tab];
        match &tab.location {
            TabLocation::ThisPc => ("This PC".to_string(), String::new()),
            TabLocation::AllIndexed => ("All Indexed Files".to_string(), String::new()),
            TabLocation::Folder(f) => {
                let trimmed = f.trim().trim_end_matches(['\\', '/']);
                let name = if trimmed.len() == 2 && trimmed.ends_with(':') {
                    format!("{}\\", trimmed)
                } else {
                    Path::new(trimmed)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or(trimmed)
                        .to_string()
                };
                (name, f.clone())
            }
        }
    }

    fn ui_nav_pane(&mut self, ui: &mut egui::Ui) {
        let pane_ctx = ui.ctx().clone();
        let mut nav_target: Option<TabLocation> = None;
        let mut new_tab_target: Option<TabLocation> = None;
        let mut unpin_target: Option<String> = None;
        let mut open_recycle = false;
        let is_dragging = self.dragging_paths.is_some();
        let mut drop_target: Option<String> = None;

        let active_loc = self.search_tabs[self.active_search_tab].location.clone();
        let active_folder_lower = match &active_loc {
            TabLocation::Folder(p) => Some(p.to_ascii_lowercase()),
            _ => None,
        };

        ui.push_id("nav_pane_scroll", |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add_space(4.0);
                    if self.config.show_preview_pane {
                        egui::CollapsingHeader::new(
                            RichText::new("Preview").strong().color(theme::ACCENT_SOFT),
                        )
                        .id_salt("sec_preview")
                        .default_open(true)
                        .show(ui, |ui| {
                            self.ui_preview_pane(&pane_ctx, ui);
                        });
                        ui.add_space(4.0);
                    }
                    if !self.config.show_nav_pane {
                        return;
                    }
                    egui::CollapsingHeader::new(
                        RichText::new("Quick Access").strong().color(theme::ACCENT_SOFT),
                    )
                    .id_salt("sec_quick")
                    .default_open(true)
                    .show(ui, |ui| {

                    let all_sel = active_loc == TabLocation::AllIndexed;
                    if ui
                        .selectable_label(all_sel, "⭐ All Indexed Files")
                        .clicked()
                    {
                        nav_target = Some(TabLocation::AllIndexed);
                    }

                    let known = self.known_folders.clone();
                    for kf in &known {
                        let is_sel = active_folder_lower.as_deref()
                            == Some(kf.path.to_ascii_lowercase().as_str());
                        let label = format!("{} {}", kf.icon, kf.name);
                        let resp = ui
                            .selectable_label(is_sel, label)
                            .on_hover_text(&kf.path);
                        if is_dragging && resp.hovered() {
                            drop_target = Some(kf.path.clone());
                            ui.painter().rect_stroke(
                                resp.rect,
                                0.0,
                                egui::Stroke::new(1.0_f32, theme::ACCENT),
                            );
                        }
                        if resp.clicked() {
                            nav_target = Some(TabLocation::Folder(kf.path.clone()));
                        }
                        if resp.middle_clicked() {
                            new_tab_target = Some(TabLocation::Folder(kf.path.clone()));
                        }
                        resp.context_menu(|ui| {
                            if ui.button("Open").clicked() {
                                nav_target = Some(TabLocation::Folder(kf.path.clone()));
                                ui.close_menu();
                            }
                            if ui.button("Open in New Tab").clicked() {
                                new_tab_target = Some(TabLocation::Folder(kf.path.clone()));
                                ui.close_menu();
                            }
                        });
                    }

                    let pinned = self.config.pinned_folders.clone();
                    for pf in &pinned {
                        let is_sel = active_folder_lower.as_deref()
                            == Some(pf.to_ascii_lowercase().as_str());
                        let short = Path::new(pf)
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or(pf.as_str());
                        let resp = ui
                            .selectable_label(is_sel, format!("📌 {}", truncate_str(short, 20)))
                            .on_hover_text(pf);
                        if is_dragging && resp.hovered() {
                            drop_target = Some(pf.clone());
                            ui.painter().rect_stroke(
                                resp.rect,
                                0.0,
                                egui::Stroke::new(1.0_f32, theme::ACCENT),
                            );
                        }
                        if resp.clicked() {
                            nav_target = Some(TabLocation::Folder(pf.clone()));
                        }
                        if resp.middle_clicked() {
                            new_tab_target = Some(TabLocation::Folder(pf.clone()));
                        }
                        resp.context_menu(|ui| {
                            if ui.button("Open in New Tab").clicked() {
                                new_tab_target = Some(TabLocation::Folder(pf.clone()));
                                ui.close_menu();
                            }
                            if ui.button("Unpin from Quick Access").clicked() {
                                unpin_target = Some(pf.clone());
                                ui.close_menu();
                            }
                        });
                    }

                    if ui.selectable_label(false, "🗑 Recycle Bin").clicked() {
                        open_recycle = true;
                    }
                    });

                    ui.add_space(6.0);
                    ui.separator();
                    ui.add_space(2.0);

                    let this_pc_sel = active_loc == TabLocation::ThisPc;
                    if ui
                        .selectable_label(
                            this_pc_sel,
                            RichText::new("🖥 This PC").strong(),
                        )
                        .clicked()
                    {
                        nav_target = Some(TabLocation::ThisPc);
                    }

                    // Render live system drives + any offline configured drives
                    let mut root_items: Vec<(String, String, &'static str)> = self
                        .system_drives
                        .iter()
                        .map(|d| (d.root_path.clone(), d.display_name(), d.kind.icon()))
                        .collect();

                    for cfg_drv in &self.config.drives {
                        let norm = normalize_windows_path(&cfg_drv.root_path);
                        if !root_items
                            .iter()
                            .any(|(r, _, _)| r.eq_ignore_ascii_case(&norm))
                        {
                            let icon = if cfg_drv.is_archive { "📦" } else { "💾" };
                            root_items.push((norm, cfg_drv.label.clone(), icon));
                        }
                    }

                    let mut toggle_expand: Option<String> = None;
                    for (root_path, label, icon) in root_items {
                        self.render_tree_node(
                            ui,
                            &root_path,
                            &label,
                            icon,
                            0,
                            active_folder_lower.as_deref(),
                            is_dragging,
                            &mut drop_target,
                            &mut nav_target,
                            &mut new_tab_target,
                            &mut toggle_expand,
                        );
                    }

                    if let Some(path) = toggle_expand {
                        if self.tree_expanded.contains(&path) {
                            self.tree_expanded.remove(&path);
                        } else {
                            self.tree_expanded.insert(path.clone());
                            if !self.tree_children_cache.contains_key(&path) {
                                let subs =
                                    list_subdirectories(Path::new(&path), self.config.show_hidden_files);
                                self.tree_children_cache.insert(path, subs);
                            }
                        }
                    }
                });
        });

        if let Some(dt) = drop_target {
            self.drop_target_folder = Some(dt);
        }
        if open_recycle {
            if let Err(e) = open_recycle_bin() {
                self.status_line = e;
            }
        }
        if let Some(p) = unpin_target {
            self.handle_item_actions(ui.ctx(), vec![ItemAction::UnpinFolder(p)]);
        }
        if let Some(loc) = nav_target {
            self.navigate_active_tab(loc, true);
        }
        if let Some(loc) = new_tab_target {
            self.open_new_explorer_tab(loc);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_tree_node(
        &self,
        ui: &mut egui::Ui,
        path: &str,
        label: &str,
        icon: &str,
        depth: usize,
        active_lower: Option<&str>,
        is_dragging: bool,
        drop_target: &mut Option<String>,
        nav_target: &mut Option<TabLocation>,
        new_tab_target: &mut Option<TabLocation>,
        toggle_expand: &mut Option<String>,
    ) {
        if depth > 6 {
            return;
        }
        let expanded = self.tree_expanded.contains(path);
        let is_selected = active_lower == Some(path.to_ascii_lowercase().as_str());

        ui.horizontal(|ui| {
            ui.add_space(depth as f32 * 12.0);
            let arrow = if expanded { "▾" } else { "▸" };
            if ui
                .add(egui::Button::new(RichText::new(arrow).small()).frame(false))
                .clicked()
            {
                *toggle_expand = Some(path.to_string());
            }
            let text = format!("{} {}", icon, truncate_str(label, 22));
            let resp = ui
                .selectable_label(is_selected, text)
                .on_hover_text(path);
            if is_dragging && resp.hovered() {
                *drop_target = Some(path.to_string());
                ui.painter().rect_stroke(
                    resp.rect,
                    0.0,
                    egui::Stroke::new(1.0_f32, theme::ACCENT),
                );
            }
            if resp.clicked() {
                *nav_target = Some(TabLocation::Folder(path.to_string()));
            }
            if resp.middle_clicked() {
                *new_tab_target = Some(TabLocation::Folder(path.to_string()));
            }
            resp.context_menu(|ui| {
                if ui.button("Open").clicked() {
                    *nav_target = Some(TabLocation::Folder(path.to_string()));
                    ui.close_menu();
                }
                if ui.button("Open in New Tab").clicked() {
                    *new_tab_target = Some(TabLocation::Folder(path.to_string()));
                    ui.close_menu();
                }
            });
        });

        if expanded {
            if let Some(children) = self.tree_children_cache.get(path) {
                for (child_name, child_path) in children.iter().take(120) {
                    self.render_tree_node(
                        ui,
                        child_path,
                        child_name,
                        "📁",
                        depth + 1,
                        active_lower,
                        is_dragging,
                        drop_target,
                        nav_target,
                        new_tab_target,
                        toggle_expand,
                    );
                }
            }
        }
    }

    fn ui_explorer_top_chrome(&mut self, ui: &mut egui::Ui) {
        // 1. Explorer Tabs Strip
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
                    .rounding(0.0)
                    .inner_margin(egui::Margin::symmetric(8.0, 3.0))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            if ui.selectable_label(selected, tab.title()).clicked() {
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
                .on_hover_text("New Seeker Tab (Ctrl+T)")
                .clicked()
            {
                add_new_tab = true;
            }
        });

        if let Some(i) = switch_to {
            self.active_search_tab = i;
            self.selected_drive_root = None;
            self.inline_rename = None;
            if self.search_tabs[i].dirty {
                self.refresh_active_tab();
            }
            self.sync_active_folder_watcher();
        }
        if let Some(i) = close_idx {
            self.close_explorer_tab(i);
        }
        if add_new_tab {
            let loc = self.search_tabs[self.active_search_tab].location.clone();
            self.open_new_explorer_tab(loc);
        }

        ui.add_space(4.0);

        // 2. Navigation Buttons + Breadcrumb Address Bar + Right Search Box
        let mut do_back = false;
        let mut do_fwd = false;
        let mut do_up = false;
        let mut do_refresh = false;
        let mut nav_crumb: Option<TabLocation> = None;
        let mut new_tab_crumb: Option<TabLocation> = None;
        let mut typed_path_submit: Option<String> = None;
        let is_dragging = self.dragging_paths.is_some();
        let mut drop_target: Option<String> = None;

        ui.horizontal(|ui| {
            let tab = &self.search_tabs[self.active_search_tab];
            let can_back = !tab.back_stack.is_empty();
            let can_fwd = !tab.forward_stack.is_empty();
            let can_up = tab.location != TabLocation::ThisPc;

            // Fixed order, always in the same place: Up, Back, Forward, Refresh.
            if crate::ui_icons::button(ui, crate::ui_icons::Icon::Up, "Up one level (Alt+Up)", can_up).clicked() {
                do_up = true;
            }
            if crate::ui_icons::button(ui, crate::ui_icons::Icon::Back, "Back (Alt+Left / Backspace)", can_back).clicked() {
                do_back = true;
            }
            if crate::ui_icons::button(ui, crate::ui_icons::Icon::Forward, "Forward (Alt+Right)", can_fwd).clicked() {
                do_fwd = true;
            }
            if crate::ui_icons::button(ui, crate::ui_icons::Icon::Refresh, "Refresh (F5)", true).clicked() {
                do_refresh = true;
            }

            let total_rem = ui.available_width().max(260.0);
            let search_w = (total_rem * 0.34).clamp(170.0, 340.0);
            let addr_w = (total_rem - search_w - 60.0).max(160.0);

            // Address Bar (Editable TextEdit with Autocomplete OR Clickable Breadcrumbs + ▸ Dropdowns)
            let show_hidden = self.config.show_hidden_files;
            let sys_drives_snap = self.system_drives.clone();
            let tab_editing = self.search_tabs[self.active_search_tab].address_editing;

            if tab_editing {
                let addr_input_now = self.search_tabs[self.active_search_tab].address_input.clone();
                if self.address_suggestions_for != addr_input_now {
                    self.address_suggestions_for = addr_input_now.clone();
                    self.address_suggestions = autocomplete_folder_paths(&addr_input_now, show_hidden);
                }

                let tab = &mut self.search_tabs[self.active_search_tab];
                let resp = { let mut __r = ui.add(egui::TextEdit::singleline(&mut tab.address_input)
                        .desired_width(addr_w)
                        .hint_text(r"Type path (e.g. E:\Videos or This PC) — Tab to autocomplete"),
                ); if crate::ui_icons::text_menu(&__r, &mut tab.address_input) { __r.mark_changed(); } __r };
                if self.focus_address_once {
                    resp.request_focus();
                    self.focus_address_once = false;
                }
                if std::mem::take(&mut self.select_address_once) {
                    let mut state = egui::TextEdit::load_state(ui.ctx(), resp.id).unwrap_or_default();
                    let end = egui::text::CCursor::new(tab.address_input.chars().count());
                    state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                        egui::text::CCursor::new(0),
                        end,
                    )));
                    state.store(ui.ctx(), resp.id);
                }
                if ui.input(|i| i.key_pressed(egui::Key::Tab)) {
                    if let Some(first) = self.address_suggestions.first() {
                        tab.address_input = first.clone();
                        resp.request_focus();
                    }
                }
                let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));

                if !self.address_suggestions.is_empty() {
                    let area_pos = egui::pos2(resp.rect.left(), resp.rect.bottom() + 2.0);
                    let mut picked_sug: Option<String> = None;
                    egui::Area::new(egui::Id::new("addr_autocomplete_popup"))
                        .order(egui::Order::Foreground)
                        .fixed_pos(area_pos)
                        .show(ui.ctx(), |ui| {
                            egui::Frame::popup(ui.style())
                                .fill(theme::BG_SURFACE)
                                .show(ui, |ui| {
                                    ui.set_min_width(addr_w.max(240.0));
                                    for sug in &self.address_suggestions {
                                        if ui.selectable_label(false, sug).clicked() {
                                            picked_sug = Some(sug.clone());
                                        }
                                    }
                                });
                        });
                    if let Some(s) = picked_sug {
                        typed_path_submit = Some(s);
                        tab.address_editing = false;
                    }
                }

                if enter {
                    typed_path_submit = Some(tab.address_input.clone());
                    tab.address_editing = false;
                } else if esc || (resp.lost_focus() && !ui.ctx().is_pointer_over_area()) {
                    tab.address_editing = false;
                }
            } else {
                let loc_snapshot = self.search_tabs[self.active_search_tab].location.clone();
                let mut activate_edit = false;

                egui::Frame::none()
                    .fill(theme::BG_BASE)
                    .stroke(egui::Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
                    .rounding(0.0)
                    .inner_margin(egui::Margin::symmetric(6.0, 3.0))
                    .show(ui, |ui| {
                        ui.set_min_width(addr_w);
                        ui.set_max_width(addr_w);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            if ui
                                .add(egui::Button::new("🖥 This PC").frame(false))
                                .clicked()
                            {
                                nav_crumb = Some(TabLocation::ThisPc);
                            }

                            // Chevron dropdown right after This PC showing all drives
                            crate::ui_icons::crumb_arrow(ui, |ui| {
                                for drv in &sys_drives_snap {
                                    if ui
                                        .button(format!("{} {}", drv.kind.icon(), drv.display_name()))
                                        .clicked()
                                    {
                                        nav_crumb = Some(TabLocation::Folder(drv.root_path.clone()));
                                        ui.close_menu();
                                    }
                                }
                            });

                            match &loc_snapshot {
                                TabLocation::ThisPc => {}
                                TabLocation::AllIndexed => {
                                    ui.label(
                                        RichText::new("All Indexed Files")
                                            .color(theme::ACCENT_SOFT),
                                    );
                                }
                                TabLocation::Folder(p) => {
                                    for (seg_name, seg_path) in path_breadcrumbs(p) {
                                        let btn_resp = ui
                                            .add(egui::Button::new(seg_name).frame(false))
                                            .on_hover_text(&seg_path);
                                        if is_dragging && btn_resp.hovered() {
                                            drop_target = Some(seg_path.clone());
                                            ui.painter().rect_stroke(
                                                btn_resp.rect,
                                                0.0,
                                                egui::Stroke::new(1.0_f32, theme::ACCENT),
                                            );
                                        }
                                        if btn_resp.clicked() {
                                            nav_crumb = Some(TabLocation::Folder(seg_path.clone()));
                                        }
                                        if btn_resp.middle_clicked() {
                                            new_tab_crumb =
                                                Some(TabLocation::Folder(seg_path.clone()));
                                        }

                                        let seg_id = ui.id().with(("crumb_dd", &seg_path));
                                        ui.push_id(seg_id, |ui| {
                                            crate::ui_icons::crumb_arrow(ui, |ui| {
                                                let subs = self
                                                    .tree_children_cache
                                                    .entry(seg_path.clone())
                                                    .or_insert_with(|| {
                                                        list_subdirectories(
                                                            Path::new(&seg_path),
                                                            show_hidden,
                                                        )
                                                    });
                                                if subs.is_empty() {
                                                    ui.label(
                                                        RichText::new("(No subfolders)")
                                                            .small()
                                                            .color(theme::TEXT_MUTED),
                                                    );
                                                } else {
                                                    egui::ScrollArea::vertical()
                                                        .max_height(320.0)
                                                        .show(ui, |ui| {
                                                            for (sub_name, sub_path) in
                                                                subs.iter().take(120)
                                                            {
                                                                let sr = ui.button(format!(
                                                                    "📁 {}",
                                                                    sub_name
                                                                ));
                                                                if sr.clicked() {
                                                                    nav_crumb = Some(
                                                                        TabLocation::Folder(
                                                                            sub_path.clone(),
                                                                        ),
                                                                    );
                                                                    ui.close_menu();
                                                                }
                                                                if sr.middle_clicked() {
                                                                    new_tab_crumb = Some(
                                                                        TabLocation::Folder(
                                                                            sub_path.clone(),
                                                                        ),
                                                                    );
                                                                    ui.close_menu();
                                                                }
                                                            }
                                                        });
                                                }
                                            });
                                        });
                                    }
                                }
                            }

                            // Clicking blank space in the breadcrumb bar activates path editing
                            let rem = ui.available_width().max(24.0);
                            let (_, edit_resp) = ui.allocate_exact_size(
                                Vec2::new(rem, 18.0),
                                egui::Sense::click(),
                            );
                            if edit_resp
                                .on_hover_text("Click to copy the path (and type a new one)")
                                .clicked()
                            {
                                activate_edit = true;
                            }
                        });
                    });

                if activate_edit {
                    let tab = &mut self.search_tabs[self.active_search_tab];
                    tab.address_input = match &tab.location {
                        TabLocation::ThisPc => "This PC".to_string(),
                        TabLocation::AllIndexed => "All Indexed".to_string(),
                        TabLocation::Folder(p) => p.clone(),
                    };
                    tab.address_editing = true;
                    self.focus_address_once = true;
                    self.select_address_once = true;
                    if let TabLocation::Folder(p) = &tab.location {
                        ui.ctx().copy_text(p.clone());
                        self.status_line = "Address copied.".to_string();
                    }
                }
            }

            // Right Search Box
            let tab = &mut self.search_tabs[self.active_search_tab];
            let hint = match &tab.location {
                TabLocation::Folder(p) if !tab.search_all_drives => {
                    let name = Path::new(p)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or(p.as_str());
                    format!("Search {}...", name)
                }
                _ => "Search indexed drives... (ext:mp4 size:>100mb)".to_string(),
            };
            let s_resp = ui.add(
                egui::TextEdit::singleline(&mut tab.query.text)
                    .hint_text(hint)
                    .desired_width(search_w),
            );
            if self.focus_search_once {
                s_resp.request_focus();
                self.focus_search_once = false;
            }
            if s_resp.changed() | crate::ui_icons::text_menu(&s_resp, &mut tab.query.text) {
                tab.dirty = true;
            }
            if !tab.query.text.is_empty() && ui.small_button("×").on_hover_text("Clear search").clicked()
            {
                tab.query.text.clear();
                tab.dirty = true;
            }
        });

        if let Some(dt) = drop_target {
            self.drop_target_folder = Some(dt);
        }
        if do_back {
            self.go_back();
        }
        if do_fwd {
            self.go_forward();
        }
        if do_up {
            self.go_up();
        }
        if do_refresh {
            self.system_drives = list_system_drives();
            self.tree_children_cache.clear();
            self.folder_sizes.invalidate();
            self.refresh_active_tab();
        }
        if let Some(loc) = nav_crumb {
            self.navigate_active_tab(loc, true);
        }
        if let Some(loc) = new_tab_crumb {
            self.open_new_explorer_tab(loc);
        }
        if let Some(raw_path) = typed_path_submit {
            let trimmed = raw_path.trim();
            if trimmed.eq_ignore_ascii_case("this pc") || trimmed.eq_ignore_ascii_case("my computer")
            {
                self.navigate_active_tab(TabLocation::ThisPc, true);
            } else if trimmed.eq_ignore_ascii_case("all indexed") {
                self.navigate_active_tab(TabLocation::AllIndexed, true);
            } else if !trimmed.is_empty() {
                let norm = normalize_windows_path(trimmed);
                let exists_disk = Path::new(&norm).exists();
                let exists_index = self
                    .db
                    .as_ref()
                    .map(|d| d.has_indexed_files_in_folder(&norm))
                    .unwrap_or(false);
                if exists_disk || exists_index {
                    self.navigate_active_tab(TabLocation::Folder(norm), true);
                } else {
                    self.status_line = format!("Path not found: {}", norm);
                }
            }
        }

        // 3. Search Filter Strip (visible when searching or in AllIndexed)
        if self.search_tabs[self.active_search_tab].is_searching() {
            ui.add_space(3.0);
            ui.horizontal_wrapped(|ui| {
                let drive_codes: Vec<(String, bool)> = self
                    .config
                    .drives
                    .iter()
                    .map(|d| (extract_drive_label(Path::new(&d.root_path)), d.is_archive))
                    .collect();

                let tab = &mut self.search_tabs[self.active_search_tab];

                if matches!(tab.location, TabLocation::Folder(_)) {
                    if ui
                        .selectable_label(!tab.search_all_drives, "📁 Current Folder")
                        .clicked()
                    {
                        tab.search_all_drives = false;
                        tab.dirty = true;
                    }
                    if ui
                        .selectable_label(tab.search_all_drives, "🖥 All Indexed Drives")
                        .clicked()
                    {
                        tab.search_all_drives = true;
                        tab.dirty = true;
                    }
                    ui.separator();
                }

                for cat in FileCategory::ALL_FILTERS {
                    if ui
                        .selectable_label(tab.query.category == cat, cat.label())
                        .clicked()
                    {
                        tab.query.category = cat;
                        tab.dirty = true;
                    }
                }

                if !matches!(tab.location, TabLocation::ThisPc)
                    && (!matches!(tab.location, TabLocation::Folder(_)) || tab.search_all_drives)
                {
                    ui.separator();
                    if ui
                        .selectable_label(tab.query.drive_filter.is_none(), "All Drives")
                        .clicked()
                    {
                        tab.query.drive_filter = None;
                        tab.dirty = true;
                    }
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
                }

                crate::ui_icons::menu_icon(ui, crate::ui_icons::Icon::Filter, "Filters", true, |ui| {
                    for (label, token) in [
                        ("MP4 files (ext:mp4)", "ext:mp4"),
                        ("Videos (kind:video)", "kind:video"),
                        ("Images (kind:image)", "kind:image"),
                        ("Large >100 MB (size:>100mb)", "size:>100mb"),
                        ("Modified Today (date:today)", "date:today"),
                        ("Modified This Week (date:week)", "date:week"),
                        ("Modified This Month (date:month)", "date:month"),
                    ] {
                        if ui.button(label).clicked() {
                            if !tab.query.text.is_empty() && !tab.query.text.ends_with(' ') {
                                tab.query.text.push(' ');
                            }
                            tab.query.text.push_str(token);
                            tab.dirty = true;
                            ui.close_menu();
                        }
                    }
                });
            });
        }

        ui.add_space(3.0);

        // 4. Explorer Command & View Toolbar
        let mut config_changed = false;
        let mut pending_actions: Vec<ItemAction> = Vec::new();
        let mut create_folder_clicked = false;

        let in_folder = self.search_tabs[self.active_search_tab]
            .current_folder()
            .map(|s| s.to_string());
        let selected_list = self.selected_paths_ordered();
        let primary_rec = self.search_tabs[self.active_search_tab]
            .primary_selected
            .as_ref()
            .and_then(|p| {
                self.search_tabs[self.active_search_tab]
                    .results
                    .iter()
                    .find(|r| &r.path == p)
                    .cloned()
            });
        let has_selection = !selected_list.is_empty();
        let can_paste = in_folder.is_some()
            && !get_clipboard_files().is_empty();

        ui.horizontal_wrapped(|ui| {
            if crate::ui_icons::button(ui, crate::ui_icons::Icon::NewFolder, "Create new folder (Ctrl+Shift+N)", in_folder.is_some()).clicked()
            {
                create_folder_clicked = true;
            }
            if crate::ui_icons::button(ui, crate::ui_icons::Icon::Cut, "Cut (Ctrl+X)", has_selection).clicked()
            {
                pending_actions.push(ItemAction::CutFiles(selected_list.clone()));
            }
            if crate::ui_icons::button(ui, crate::ui_icons::Icon::Copy, "Copy (Ctrl+C)", has_selection).clicked()
            {
                pending_actions.push(ItemAction::CopyFiles(selected_list.clone()));
            }
            if crate::ui_icons::button(ui, crate::ui_icons::Icon::Paste, "Paste (Ctrl+V)", can_paste).clicked()
            {
                if let Some(ref dir) = in_folder {
                    pending_actions.push(ItemAction::PasteInto(dir.clone()));
                }
            }
            if crate::ui_icons::button(ui, crate::ui_icons::Icon::Rename, "Rename (F2)", primary_rec.is_some()).clicked()
            {
                if let Some(rec) = primary_rec.clone() {
                    pending_actions.push(ItemAction::BeginRename(rec));
                }
            }
            if crate::ui_icons::button(ui, crate::ui_icons::Icon::Delete, "Move to Recycle Bin (Del)", has_selection).clicked()
            {
                pending_actions.push(ItemAction::Trash(selected_list.clone()));
            }

            let prop_target = primary_rec
                .as_ref()
                .map(|r| r.path.clone())
                .or_else(|| self.selected_drive_root.clone())
                .or_else(|| in_folder.clone());
            if crate::ui_icons::button(ui, crate::ui_icons::Icon::Info, "Windows Properties (Alt+Enter)", prop_target.is_some()).clicked()
            {
                if let Some(p) = prop_target {
                    pending_actions.push(ItemAction::OpenProperties(p));
                }
            }

            ui.separator();
            if crate::ui_icons::button(ui, crate::ui_icons::Icon::SelectAll, "Select all (Ctrl+A)", true).clicked() {
                self.select_all_active();
            }
            if crate::ui_icons::button(ui, crate::ui_icons::Icon::SelectNone, "Select none (Esc)", has_selection).clicked() {
                self.select_none_active();
            }
            if crate::ui_icons::button(ui, crate::ui_icons::Icon::InvertSelection, "Invert selection (Ctrl+I)", true).clicked() {
                self.invert_selection_active();
            }
            ui.separator();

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

            let mut autofit_all_toolbar = false;
            if self.config.view_mode == ViewMode::Details {
                crate::ui_icons::menu_icon(ui, crate::ui_icons::Icon::Columns, "Columns", false, |ui| {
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
                        ui.memory_mut(|m| m.close_popup());
                    }
                    if ui.button("⚙ More… (Choose Details)").clicked() {
                        self.show_choose_details = true;
                        ui.memory_mut(|m| m.close_popup());
                    }
                    if ui.button("↺ Reset Columns").clicked() {
                        self.config.column_specs = default_column_specs();
                        config_changed = true;
                        ui.memory_mut(|m| m.close_popup());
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

            if ui
                .checkbox(&mut self.config.show_hidden_files, "Hidden")
                .on_hover_text("Show hidden & system files")
                .changed()
            {
                config_changed = true;
                self.tree_children_cache.clear();
                self.search_tabs[self.active_search_tab].dirty = true;
            }
            if ui
                .checkbox(&mut self.config.show_file_extensions, "Ext")
                .on_hover_text("Show file name extensions")
                .changed()
            {
                config_changed = true;
            }
            if ui
                .checkbox(&mut self.config.show_item_checkboxes, "Check")
                .on_hover_text("Item check boxes")
                .changed()
            {
                config_changed = true;
            }

            if ui
                .selectable_label(self.config.show_nav_pane, "◧ Nav")
                .on_hover_text("Toggle Navigation Pane")
                .clicked()
            {
                self.config.show_nav_pane = !self.config.show_nav_pane;
                config_changed = true;
            }
            if ui
                .selectable_label(self.config.show_preview_pane, "◫ Preview")
                .on_hover_text("Toggle Preview Pane (Alt+P)")
                .clicked()
            {
                self.config.show_preview_pane = !self.config.show_preview_pane;
                config_changed = true;
            }
        });

        if config_changed {
            let _ = self.config.save();
        }
        if create_folder_clicked {
            self.create_folder_in_active_dir();
        }
        if !pending_actions.is_empty() {
            self.handle_item_actions(ui.ctx(), pending_actions);
        }
    }

    fn ui_this_pc_view(&mut self, ui: &mut egui::Ui) {
        let mut open_folder: Option<String> = None;
        let mut open_new_tab: Option<String> = None;
        let mut scan_drive: Option<String> = None;
        let mut open_in_win_explorer: Option<String> = None;
        let mut open_props: Option<String> = None;

        if !ui.ctx().wants_keyboard_input()
            && ui.input(|i| !i.modifiers.alt && i.key_pressed(egui::Key::Enter))
        {
            if let Some(ref sel) = self.selected_drive_root {
                open_folder = Some(sel.clone());
            }
        }

        let known = self.known_folders.clone();
        let sys_drives = self.system_drives.clone();

        // Include any configured offline archive drives that are not currently mounted
        let mut offline_configs: Vec<DriveConfig> = Vec::new();
        for cfg in &self.config.drives {
            let norm = normalize_windows_path(&cfg.root_path);
            if !sys_drives
                .iter()
                .any(|d| d.root_path.eq_ignore_ascii_case(&norm))
            {
                offline_configs.push(cfg.clone());
            }
        }

        let mut scroll_bg: Option<egui::Response> = None;
        ui.push_id("this_pc_scroll", |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    scroll_bg = Some(ui.interact(
                        ui.clip_rect(),
                        ui.id().with("this_pc_scroll_bg"),
                        egui::Sense::click(),
                    ));
                    ui.add_space(6.0);

                    // 1. Folders section (plus Recycle Bin)
                    let mut open_recycle = false;
                    if !known.is_empty() || cfg!(windows) {
                        egui::CollapsingHeader::new(
                            RichText::new(format!(
                                "Folders ({})",
                                known.len() + usize::from(cfg!(windows))
                            ))
                            .strong(),
                        )
                        .default_open(true)
                        .show(ui, |ui| {
                            let card_w = 210.0;
                            let cols = ((ui.available_width() / (card_w + 10.0)).floor() as usize).max(1);
                            for chunk in known.chunks(cols) {
                                ui.horizontal(|ui| {
                                    for kf in chunk {
                                        let is_sel = self.selected_drive_root.as_deref()
                                            == Some(kf.path.as_str());
                                        let (fill, stroke) = if is_sel {
                                            (theme::BG_SELECTED, egui::Stroke::new(1.0_f32, theme::BORDER_ACTIVE))
                                        } else {
                                            (Color32::TRANSPARENT, egui::Stroke::NONE)
                                        };
                                        let frame_resp = egui::Frame::none()
                                            .fill(fill)
                                            .rounding(0.0)
                                            .stroke(stroke)
                                            .inner_margin(egui::Margin::symmetric(10.0, 8.0))
                                            .show(ui, |ui| {
                                                ui.set_width(card_w - 20.0);
                                                ui.horizontal(|ui| {
                                                    ui.label(RichText::new(kf.icon).size(22.0));
                                                    ui.vertical(|ui| {
                                                        ui.label(RichText::new(&kf.name).strong());
                                                        ui.label(
                                                            RichText::new(truncate_str(&kf.path, 24))
                                                                .small()
                                                                .color(Color32::GRAY),
                                                        );
                                                    });
                                                });
                                            })
                                            .response;
                                        let resp = ui.interact(
                                            frame_resp.rect,
                                            ui.id().with(("this_pc_folder", &kf.path)),
                                            egui::Sense::click(),
                                        );
                                        if resp.hovered() {
                                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                            if !is_sel {
                                                ui.painter().rect_filled(
                                                    frame_resp.rect,
                                                    0.0,
                                                    Color32::from_rgba_unmultiplied(255, 255, 255, 14),
                                                );
                                            }
                                        }
                                        if resp.clicked() {
                                            self.selected_drive_root = Some(kf.path.clone());
                                        }
                                        if resp.double_clicked() {
                                            open_folder = Some(kf.path.clone());
                                        }
                                        if resp.middle_clicked() {
                                            open_new_tab = Some(kf.path.clone());
                                        }
                                        resp.context_menu(|ui| {
                                            if ui.button("▶ Open").clicked() {
                                                open_folder = Some(kf.path.clone());
                                                ui.close_menu();
                                            }
                                            if ui.button("➕ Open in New Tab").clicked() {
                                                open_new_tab = Some(kf.path.clone());
                                                ui.close_menu();
                                            }
                                            if ui.button("📂 Open in Windows Explorer").clicked() {
                                                open_in_win_explorer = Some(kf.path.clone());
                                                ui.close_menu();
                                            }
                                            if ui.button("ℹ Properties").clicked() {
                                                open_props = Some(kf.path.clone());
                                                ui.close_menu();
                                            }
                                        });
                                    }
                                });
                                ui.add_space(6.0);
                            }

                            if cfg!(windows) {
                                let rb_resp = egui::Frame::none()
                                    .fill(Color32::TRANSPARENT)
                                    .rounding(0.0)
                                    .inner_margin(egui::Margin::symmetric(10.0, 8.0))
                                    .show(ui, |ui| {
                                        ui.set_width(card_w - 20.0);
                                        ui.horizontal(|ui| {
                                            ui.label(RichText::new("🗑").size(22.0));
                                            ui.vertical(|ui| {
                                                ui.label(RichText::new("Recycle Bin").strong());
                                                ui.label(
                                                    RichText::new("Windows Recycle Bin")
                                                        .small()
                                                        .color(Color32::GRAY),
                                                );
                                            });
                                        });
                                    })
                                    .response;
                                let rb_click = ui.interact(
                                    rb_resp.rect,
                                    ui.id().with("this_pc_recycle_bin"),
                                    egui::Sense::click(),
                                );
                                if rb_click.hovered() {
                                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                    ui.painter().rect_filled(
                                        rb_resp.rect,
                                        0.0,
                                        Color32::from_rgba_unmultiplied(255, 255, 255, 14),
                                    );
                                }
                                if rb_click.double_clicked() {
                                    open_recycle = true;
                                }
                                rb_click.context_menu(|ui| {
                                    if ui.button("▶ Open Recycle Bin").clicked() {
                                        open_recycle = true;
                                        ui.close_menu();
                                    }
                                });
                            }
                        });
                    }
                    if open_recycle {
                        if let Err(e) = open_recycle_bin() {
                            self.status_line = e;
                        }
                    }

                    ui.add_space(8.0);

                    // 2. Devices and drives section
                    let total_drives = sys_drives.len() + offline_configs.len();
                    egui::CollapsingHeader::new(
                        RichText::new(format!("Devices and drives ({})", total_drives)).strong(),
                    )
                    .default_open(true)
                    .show(ui, |ui| {
                        let card_w = 275.0;
                        let cols = ((ui.available_width() / (card_w + 10.0)).floor() as usize).max(1);
                        for chunk in sys_drives.chunks(cols) {
                            ui.horizontal(|ui| {
                                for drv in chunk {
                                    let is_sel = self.selected_drive_root.as_deref()
                                        == Some(drv.root_path.as_str());
                                    let fill = if is_sel {
                                        theme::BG_SELECTED
                                    } else {
                                        Color32::TRANSPARENT
                                    };
                                    let indexed_cnt = self
                                        .drive_stats
                                        .iter()
                                        .find(|s| {
                                            normalize_windows_path(&s.root_path)
                                                .eq_ignore_ascii_case(&drv.root_path)
                                        })
                                        .map(|s| s.file_count);
                                    let is_arch = self
                                        .config
                                        .drives
                                        .iter()
                                        .any(|c| {
                                            c.is_archive
                                                && normalize_windows_path(&c.root_path)
                                                    .eq_ignore_ascii_case(&drv.root_path)
                                        });

                                    let frame_resp = egui::Frame::none()
                                        .fill(fill)
                                        .rounding(0.0)
                                        .stroke(if is_sel {
                                            egui::Stroke::new(1.0_f32, theme::BORDER_ACTIVE)
                                        } else {
                                            egui::Stroke::NONE
                                        })
                                        .inner_margin(egui::Margin::symmetric(10.0, 8.0))
                                        .show(ui, |ui| {
                                            ui.set_width(card_w - 20.0);
                                            ui.horizontal(|ui| {
                                                {
                                                    let full = drv.is_ready && drv.total_bytes > 0
                                                        && (drv.used_bytes() as f32 / drv.total_bytes as f32) >= 0.90;
                                                    let art = if !drv.is_ready {
                                                        crate::art::Art::DriveOffline
                                                    } else if full {
                                                        crate::art::Art::DriveRed
                                                    } else {
                                                        crate::art::Art::DriveGray
                                                    };
                                                    let (ir, _) = ui.allocate_exact_size(Vec2::splat(52.0), egui::Sense::hover());
                                                    if !crate::art::paint_art(ui, art, ir, Color32::WHITE) {
                                                        ui.painter().text(ir.center(), egui::Align2::CENTER_CENTER, drv.kind.icon(), egui::FontId::proportional(26.0), theme::TEXT_PRIMARY);
                                                    }
                                                }
                                                ui.vertical(|ui| {
                                                    ui.horizontal(|ui| {
                                                        ui.label(
                                                            RichText::new(drv.display_name()).strong(),
                                                        );
                                                        if is_arch {
                                                            ui.label(
                                                                RichText::new("Archive")
                                                                    .small()
                                                                    .color(Color32::from_rgb(255, 195, 100)),
                                                            );
                                                        }
                                                    });

                                                    if drv.is_ready && drv.total_bytes > 0 {
                                                        let frac = (drv.used_bytes() as f32
                                                            / drv.total_bytes as f32)
                                                            .clamp(0.0, 1.0);
                                                        let bar_color = if frac >= 0.90 {
                                                            Color32::from_rgb(224, 82, 82)
                                                        } else {
                                                            Color32::from_rgb(64, 190, 96)
                                                        };
                                                        let anim_cfg = self.config.anim.clone();
                                                        let frac = crate::anim::value(
                                                            ui.ctx(),
                                                            egui::Id::new(("drive_bar", &drv.root_path)),
                                                            frac,
                                                            anim_cfg.drive_bars,
                                                            &anim_cfg,
                                                            0.7,
                                                        );
                                                        let (bar_rect, _) = ui.allocate_exact_size(
                                                            Vec2::new(card_w - 72.0, 10.0),
                                                            egui::Sense::hover(),
                                                        );
                                                        ui.painter().rect_filled(
                                                            bar_rect,
                                                            0.0,
                                                            Color32::from_rgb(48, 52, 62),
                                                        );
                                                        let filled_w = (bar_rect.width() * frac).max(2.0);
                                                        let filled_rect = egui::Rect::from_min_size(
                                                            bar_rect.min,
                                                            Vec2::new(filled_w, bar_rect.height()),
                                                        );
                                                        ui.painter().rect_filled(filled_rect, 0.0, bar_color);

                                                        ui.label(
                                                            RichText::new(format!(
                                                                "{} free of {}",
                                                                format_bytes(drv.free_bytes as i64),
                                                                format_bytes(drv.total_bytes as i64)
                                                            ))
                                                            .small()
                                                            .color(Color32::LIGHT_GRAY),
                                                        );
                                                    } else {
                                                        ui.label(
                                                            RichText::new("Drive not ready")
                                                                .small()
                                                                .color(Color32::GRAY),
                                                        );
                                                    }

                                                    if let Some(cnt) = indexed_cnt {
                                                        if cnt > 0 {
                                                            ui.label(
                                                                RichText::new(format!(
                                                                    "{} indexed in Hanap",
                                                                    cnt
                                                                ))
                                                                .small()
                                                                .color(Color32::from_rgb(130, 215, 255)),
                                                            );
                                                        }
                                                    }
                                                });
                                            });
                                        })
                                        .response;

                                    let resp = ui.interact(
                                        frame_resp.rect,
                                        ui.id().with(("this_pc_drive", &drv.root_path)),
                                        egui::Sense::click(),
                                    );
                                    if resp.hovered() {
                                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                        if !is_sel {
                                            ui.painter().rect_filled(
                                                frame_resp.rect,
                                                0.0,
                                                Color32::from_rgba_unmultiplied(255, 255, 255, 14),
                                            );
                                        }
                                    }
                                    if resp.clicked() {
                                        self.selected_drive_root = Some(drv.root_path.clone());
                                    }
                                    if resp.double_clicked() {
                                        open_folder = Some(drv.root_path.clone());
                                    }
                                    if resp.middle_clicked() {
                                        open_new_tab = Some(drv.root_path.clone());
                                    }
                                    resp.context_menu(|ui| {
                                        if ui.button("▶ Open").clicked() {
                                            open_folder = Some(drv.root_path.clone());
                                            ui.close_menu();
                                        }
                                        if ui.button("➕ Open in New Tab").clicked() {
                                            open_new_tab = Some(drv.root_path.clone());
                                            ui.close_menu();
                                        }
                                        ui.separator();
                                        if ui.button("🔄 Scan in Hanap").clicked() {
                                            scan_drive = Some(drv.root_path.clone());
                                            ui.close_menu();
                                        }
                                        if ui.button("📂 Open in Windows Explorer").clicked() {
                                            open_in_win_explorer = Some(drv.root_path.clone());
                                            ui.close_menu();
                                        }
                                        if ui.button("ℹ Properties").clicked() {
                                            open_props = Some(drv.root_path.clone());
                                            ui.close_menu();
                                        }
                                    });
                                }
                            });
                            ui.add_space(6.0);
                        }

                        if !offline_configs.is_empty() {
                            ui.add_space(4.0);
                            ui.horizontal_wrapped(|ui| {
                                for cfg in &offline_configs {
                                    let norm = normalize_windows_path(&cfg.root_path);
                                    let is_sel = self.selected_drive_root.as_deref()
                                        == Some(norm.as_str());
                                    let frame_resp = egui::Frame::none()
                                        .fill(if is_sel {
                                            theme::BG_SELECTED
                                        } else {
                                            Color32::TRANSPARENT
                                        })
                                        .rounding(0.0)
                                        .stroke(if is_sel {
                                            egui::Stroke::new(1.0_f32, theme::BORDER_ACTIVE)
                                        } else {
                                            egui::Stroke::NONE
                                        })
                                        .inner_margin(egui::Margin::symmetric(10.0, 8.0))
                                        .show(ui, |ui| {
                                            ui.set_width(card_w - 20.0);
                                            ui.label(
                                                RichText::new(format!("📦 {} ({})", cfg.label, norm))
                                                    .strong(),
                                            );
                                            ui.label(
                                                RichText::new("Offline — browse cached SQLite index")
                                                    .small()
                                                    .color(Color32::from_rgb(255, 195, 100)),
                                            );
                                        })
                                        .response;
                                    let resp = ui.interact(
                                        frame_resp.rect,
                                        ui.id().with(("this_pc_offline", &norm)),
                                        egui::Sense::click(),
                                    );
                                    if resp.hovered() {
                                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                    }
                                    if resp.double_clicked() {
                                        open_folder = Some(norm.clone());
                                    }
                                    if resp.clicked() {
                                        self.selected_drive_root = Some(norm.clone());
                                    }
                                    resp.context_menu(|ui| {
                                        if ui.button("▶ Open").clicked() {
                                            open_folder = Some(norm.clone());
                                            ui.close_menu();
                                        }
                                        if ui.button("➕ Open in New Tab").clicked() {
                                            open_new_tab = Some(norm.clone());
                                            ui.close_menu();
                                        }
                                    });
                                }
                            });
                        }
                    });
                });
        });

        if let Some(bg) = scroll_bg {
            if bg.clicked() {
                self.selected_drive_root = None;
            }
            self.attach_background_context_menu(&bg);
        }

        if let Some(f) = open_folder {
            self.navigate_active_tab(TabLocation::Folder(f), true);
        }
        if let Some(f) = open_new_tab {
            self.open_new_explorer_tab(TabLocation::Folder(f));
        }
        if let Some(d) = scan_drive {
            self.trigger_scan_drive(d);
        }
        if let Some(p) = open_in_win_explorer {
            let _ = open_file(&p);
        }
        if let Some(p) = open_props {
            if let Err(e) = open_properties_dialog(&p) {
                self.status_line = e;
            }
        }
    }

    fn attach_background_context_menu(&mut self, resp: &egui::Response) {
        let in_folder = self.search_tabs[self.active_search_tab]
            .current_folder()
            .map(|s| s.to_string());
        let has_clip = !get_clipboard_files().is_empty();

        let mut new_view: Option<ViewMode> = None;
        let mut toggle_checkboxes = false;
        let mut new_sort: Option<ColumnId> = None;
        let mut new_sort_order: Option<SortOrder> = None;
        let mut new_group: Option<GroupBy> = None;
        let mut do_refresh = false;
        let mut do_paste: Option<String> = None;
        let mut do_new_folder = false;
        let mut do_new_txt = false;
        let mut do_pin: Option<String> = None;
        let mut do_scan: Option<String> = None;
        let mut do_win_exp: Option<String> = None;
        let mut do_ps: Option<String> = None;
        let mut do_win_menu: Option<String> = None;

        resp.context_menu(|ui| {
            ui.menu_button("👁 View", |ui| {
                for vm in ViewMode::ALL {
                    if ui
                        .selectable_label(self.config.view_mode == vm, vm.label())
                        .clicked()
                    {
                        new_view = Some(vm);
                        ui.close_menu();
                    }
                }
                ui.separator();
                let mut cb = self.config.show_item_checkboxes;
                if ui.checkbox(&mut cb, "Item check boxes").changed() {
                    toggle_checkboxes = true;
                    ui.close_menu();
                }
            });
            ui.menu_button("↕ Sort by", |ui| {
                let cur_sort = self.search_tabs[self.active_search_tab].query.sort_field;
                let cur_order = self.search_tabs[self.active_search_tab].query.sort_order;
                for sf in ColumnId::ALL {
                    if ui.selectable_label(cur_sort == sf, sf.label()).clicked() {
                        new_sort = Some(sf);
                        ui.close_menu();
                    }
                }
                ui.separator();
                if ui
                    .selectable_label(cur_order == SortOrder::Asc, "↑ Ascending")
                    .clicked()
                {
                    new_sort_order = Some(SortOrder::Asc);
                    ui.close_menu();
                }
                if ui
                    .selectable_label(cur_order == SortOrder::Desc, "↓ Descending")
                    .clicked()
                {
                    new_sort_order = Some(SortOrder::Desc);
                    ui.close_menu();
                }
            });
            ui.menu_button("🗂 Group by", |ui| {
                for gb in GroupBy::ALL {
                    if ui
                        .selectable_label(self.config.group_by == gb, gb.label())
                        .clicked()
                    {
                        new_group = Some(gb);
                        ui.close_menu();
                    }
                }
            });
            if ui.button("⟳ Refresh (F5)").clicked() {
                do_refresh = true;
                ui.close_menu();
            }

            if let Some(ref dir) = in_folder {
                ui.separator();
                if ui
                    .add_enabled(has_clip, egui::Button::new("📌 Paste (Ctrl+V)"))
                    .clicked()
                {
                    do_paste = Some(dir.clone());
                    ui.close_menu();
                }
                ui.menu_button("➕ New", |ui| {
                    if ui.button("📁 Folder (Ctrl+Shift+N)").clicked() {
                        do_new_folder = true;
                        ui.close_menu();
                    }
                    if ui.button("📄 Text Document").clicked() {
                        do_new_txt = true;
                        ui.close_menu();
                    }
                });
                ui.separator();
                if ui.button("📌 Pin Folder to Quick Access").clicked() {
                    do_pin = Some(dir.clone());
                    ui.close_menu();
                }
                if ui.button("🔄 Scan Folder in Hanap").clicked() {
                    do_scan = Some(dir.clone());
                    ui.close_menu();
                }
                if ui.button("📂 Open in Windows Explorer").clicked() {
                    do_win_exp = Some(dir.clone());
                    ui.close_menu();
                }
                if ui.button("💻 Open PowerShell Here").clicked() {
                    do_ps = Some(dir.clone());
                    ui.close_menu();
                }
                if cfg!(windows) && ui.button("⋯ More Windows options").clicked() {
                    do_win_menu = Some(dir.clone());
                    ui.close_menu();
                }
            }
        });

        if let Some(vm) = new_view {
            self.config.view_mode = vm;
            let _ = self.config.save();
        }
        if toggle_checkboxes {
            self.config.show_item_checkboxes = !self.config.show_item_checkboxes;
            let _ = self.config.save();
        }
        if let Some(sf) = new_sort {
            self.toggle_sort_column(sf);
        }
        if let Some(ord) = new_sort_order {
            let tab = &mut self.search_tabs[self.active_search_tab];
            tab.query.sort_order = ord;
            tab.dirty = true;
        }
        if let Some(gb) = new_group {
            self.config.group_by = gb;
            let _ = self.config.save();
        }
        if do_refresh {
            self.system_drives = list_system_drives();
            self.tree_children_cache.clear();
            self.folder_sizes.invalidate();
            self.refresh_active_tab();
        }
        if let Some(dir) = do_paste {
            let ctx_copy = resp.ctx.clone();
            self.handle_item_actions(&ctx_copy, vec![ItemAction::PasteInto(dir)]);
        }
        if do_new_folder {
            self.create_folder_in_active_dir();
        }
        if do_new_txt {
            self.create_text_file_in_active_dir();
        }
        if let Some(dir) = do_pin {
            let ctx_copy = resp.ctx.clone();
            self.handle_item_actions(&ctx_copy, vec![ItemAction::PinFolder(dir)]);
        }
        if let Some(dir) = do_scan {
            self.trigger_scan_drive(dir);
        }
        if let Some(dir) = do_win_exp {
            let _ = open_file(&dir);
        }
        if let Some(dir) = do_win_menu {
            self.show_windows_background_menu(dir);
        }
        if let Some(dir) = do_ps {
            if let Err(e) = open_terminal_here(&dir) {
                self.status_line = e;
            }
        }
    }

    fn ui_details_view(&mut self, ctx: &Context, ui: &mut egui::Ui) {
        let sort_field = self.search_tabs[self.active_search_tab].query.sort_field;
        let sort_arrow = self.search_tabs[self.active_search_tab].query.sort_order.arrow();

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

        let menu_snapshot: Vec<(ColumnId, bool)> = self
            .config
            .column_specs
            .iter()
            .map(|c| (c.id, c.visible))
            .collect();

        let mut actions: Vec<ItemAction> = Vec::new();
        let show_ext = self.config.show_file_extensions;
        let cut_set: HashSet<String> = if self.clipboard_is_cut {
            self.clipboard_paths.iter().cloned().collect()
        } else {
            HashSet::new()
        };
        let pinned_snapshot = self.config.pinned_folders.clone();
        let row_height = (self.config.ui_font_size * 2.0).max(28.0);
        let header_height = 30.0;
        let header_font_size = (self.config.ui_font_size - 1.5).max(12.0);
        let row_font_size = self.config.ui_font_size;

        let mut scroll_bg: Option<egui::Response> = None;
        let mut scroll_out_metrics: Option<(f32, f32)> = None;
        let mut drop_col_target: Option<usize> = None;

        ui.push_id("details_h_scroll", |ui| {
            egui::ScrollArea::horizontal()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let header_resp = egui::Frame::none()
                        .fill(theme::BG_BASE)
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 0.0;
                                let col_count = self.config.column_specs.len();
                                for spec_idx in 0..col_count {
                                    if !self.config.column_specs[spec_idx].visible {
                                        continue;
                                    }
                                    let col_id = self.config.column_specs[spec_idx].id;
                                    let col_width = self.config.column_specs[spec_idx].width;
                                    let is_sorted = sort_field == col_id;
                                    let title = if is_sorted {
                                        format!("{} {}", col_id.label(), sort_arrow)
                                    } else {
                                        col_id.label().to_string()
                                    };
                                    let resp = details_header_cell(
                                        ui,
                                        col_width,
                                        header_height,
                                        &title,
                                        is_sorted,
                                        header_font_size,
                                    );
                                    if resp.drag_started() {
                                        self.dragging_col = Some(spec_idx);
                                    }
                                    if let Some(drag_idx) = self.dragging_col {
                                        if drag_idx != spec_idx
                                            && ctx.pointer_latest_pos().is_some_and(|p| resp.rect.contains(p))
                                        {
                                            drop_col_target = Some(spec_idx);
                                            let bar_x = if spec_idx < drag_idx {
                                                resp.rect.left() + 1.0
                                            } else {
                                                resp.rect.right() - 1.0
                                            };
                                            ui.painter().line_segment(
                                                [
                                                    egui::pos2(bar_x, resp.rect.top() + 3.0),
                                                    egui::pos2(bar_x, resp.rect.bottom() - 3.0),
                                                ],
                                                egui::Stroke::new(2.0_f32, theme::ACCENT),
                                            );
                                        }
                                    }
                                    if resp.clicked() {
                                        clicked_sort = Some(col_id);
                                    }
                                    resp.context_menu(|ui| {
                                        if ui.button("↔ Size Column to Fit").clicked() {
                                            autofit_col = Some(col_id);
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

                                    let mut w = self.config.column_specs[spec_idx].width;
                                    let (drag_stopped, dbl_clicked) = column_resizer(
                                        ui,
                                        &mut w,
                                        col_id.min_width(),
                                        col_id.max_width(),
                                        header_height,
                                    );
                                    self.config.column_specs[spec_idx].width = w;
                                    if drag_stopped {
                                        save_columns = true;
                                    }
                                    if dbl_clicked {
                                        autofit_col = Some(col_id);
                                    }
                                }
                            });
                        })
                        .response;
                    let _ = header_resp;

                    if let Some(drag_idx) = self.dragging_col {
                        if !ctx.input(|i| i.pointer.primary_down()) {
                            if let Some(dst_idx) = drop_col_target {
                                if dst_idx != drag_idx && dst_idx < self.config.column_specs.len() {
                                    let col = self.config.column_specs.remove(drag_idx);
                                    self.config.column_specs.insert(dst_idx, col);
                                    save_columns = true;
                                }
                            }
                            self.dragging_col = None;
                        }
                    }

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

                    let selection_snapshot: Vec<String> = self.search_tabs
                        [self.active_search_tab]
                        .selected_paths
                        .iter()
                        .cloned()
                        .collect();

                    let restore_y = self.search_tabs[self.active_search_tab]
                        .restore_scroll_y
                        .take();

                    if self.config.group_by == GroupBy::None {
                        let total_rows =
                            self.search_tabs[self.active_search_tab].results.len();
                        ui.push_id("details_flat_scroll", |ui| {
                            let mut scroll =
                                egui::ScrollArea::vertical().auto_shrink([false, false]);
                            if let Some(y) = restore_y {
                                scroll = scroll.vertical_scroll_offset(y);
                            }
                            let out = scroll.show_rows(ui, row_height, total_rows, |ui, row_range| {
                                scroll_bg = Some(ui.interact(
                                    ui.clip_rect(),
                                    ui.id().with("scroll_bg_ctx"),
                                    egui::Sense::click_and_drag(),
                                ));
                                ui.spacing_mut().item_spacing.y = 0.0;
                                for idx in row_range {
                                    let rec = self.search_tabs[self.active_search_tab].results
                                        [idx]
                                        .clone();
                                    let is_sel = self.search_tabs[self.active_search_tab]
                                        .selected_paths
                                        .contains(&rec.path);
                                    let is_cut = cut_set.contains(&rec.path);
                                    let disp_name = display_name_for(&rec, show_ext);
                                    self.render_details_row(
                                        ctx,
                                        ui,
                                        idx,
                                        &rec,
                                        &disp_name,
                                        is_sel,
                                        is_cut,
                                        0.0,
                                        row_height,
                                        row_font_size,
                                        &visible_cols,
                                        &selection_snapshot,
                                        &pinned_snapshot,
                                        &mut actions,
                                    );
                                }
                            });
                            scroll_out_metrics =
                                Some((out.state.offset.y, out.inner_rect.height()));
                        });
                    } else {
                        let groups = group_results(
                            &self.search_tabs[self.active_search_tab].results,
                            self.config.group_by,
                        );
                        ui.push_id("details_grouped_scroll", |ui| {
                            let mut scroll =
                                egui::ScrollArea::vertical().auto_shrink([false, false]);
                            if let Some(y) = restore_y {
                                scroll = scroll.vertical_scroll_offset(y);
                            }
                            let out = scroll.show(ui, |ui| {
                                scroll_bg = Some(ui.interact(
                                    ui.clip_rect(),
                                    ui.id().with("scroll_bg_ctx"),
                                    egui::Sense::click_and_drag(),
                                ));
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
                                            let rec = self.search_tabs
                                                [self.active_search_tab]
                                                .results[idx]
                                                .clone();
                                            let is_sel = self.search_tabs
                                                [self.active_search_tab]
                                                .selected_paths
                                                .contains(&rec.path);
                                            let is_cut = cut_set.contains(&rec.path);
                                            let disp_name =
                                                display_name_for(&rec, show_ext);
                                            self.render_details_row(
                                                ctx,
                                                ui,
                                                idx,
                                                &rec,
                                                &disp_name,
                                                is_sel,
                                                is_cut,
                                                18.0,
                                                row_height,
                                                row_font_size,
                                                &visible_cols,
                                                &selection_snapshot,
                                                &pinned_snapshot,
                                                &mut actions,
                                            );
                                        }
                                    });
                                }
                            });
                            scroll_out_metrics =
                                Some((out.state.offset.y, out.inner_rect.height()));
                        });
                    }
                });
        });

        if let Some((off_y, vp_h)) = scroll_out_metrics {
            let bounds = if self.config.group_by == GroupBy::None {
                self.selected_index()
                    .map(|i| (i as f32 * row_height, (i + 1) as f32 * row_height))
            } else {
                None
            };
            self.apply_scroll_tracking(off_y, vp_h, bounds);
        }

        self.handle_scroll_bg_and_marquee(ctx, scroll_bg);

        if !actions.is_empty() {
            self.handle_item_actions(ctx, actions);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_details_row(
        &mut self,
        ctx: &Context,
        ui: &mut egui::Ui,
        idx: usize,
        rec: &FileRecord,
        disp_name: &str,
        is_selected: bool,
        is_cut: bool,
        indent_offset: f32,
        row_height: f32,
        font_size: f32,
        visible_cols: &[ColumnSpec],
        selected_snapshot: &[String],
        pinned_snapshot: &[String],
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

        let (row_rect, resp) = ui.allocate_exact_size(
            Vec2::new(total_w.max(60.0), row_height),
            egui::Sense::click_and_drag(),
        );
        let resp = resp.on_hover_text(&rec.path);
        let mut cb_rect: Option<egui::Rect> = None;

        if ui.is_rect_visible(row_rect) {
            let highlight_rect = row_rect.shrink2(Vec2::new(2.0, 1.0));
            if is_selected {
                ui.painter()
                    .rect_filled(highlight_rect, 0.0, theme::BG_SELECTED);
                ui.painter().rect_stroke(
                    highlight_rect,
                    0.0,
                    egui::Stroke::new(1.0_f32, theme::BORDER_ACTIVE),
                );
                let accent_bar = egui::Rect::from_min_size(
                    egui::pos2(highlight_rect.left() + 1.0, highlight_rect.top() + 3.0),
                    Vec2::new(3.0, (highlight_rect.height() - 6.0).max(4.0)),
                );
                ui.painter().rect_filled(accent_bar, 0.0, theme::ACCENT);
            } else if resp.hovered() {
                ui.painter()
                    .rect_filled(highlight_rect, 0.0, theme::BG_HOVER);
            }

            if self.config.show_item_checkboxes {
                let r = egui::Rect::from_min_size(
                    egui::pos2(row_rect.left() + 6.0, row_rect.center().y - 7.0),
                    Vec2::new(14.0, 14.0),
                );
                cb_rect = self.paint_item_checkbox(ui, r, is_selected, resp.hovered());
            }

            let clip = ui.clip_rect();
            let mut x = row_rect.left();
            let cb_pad = if self.config.show_item_checkboxes {
                20.0
            } else {
                0.0
            };

            for (i, col) in visible_cols.iter().enumerate() {
                let col_w = if i == 0 {
                    (col.width - indent_offset).max(60.0)
                } else {
                    col.width
                };
                let left_pad = if i == 0 { 8.0 + cb_pad } else { 8.0 };
                let text_rect = egui::Rect::from_min_max(
                    egui::pos2(x + left_pad, row_rect.top()),
                    egui::pos2((x + col_w - 4.0).max(x + left_pad), row_rect.bottom()),
                );
                if col.id == ColumnId::Name
                    && self.render_inline_rename_at(ui, text_rect.shrink2(Vec2::new(0.0, 2.0)), &rec.path)
                {
                    x += col_w + 8.0;
                    continue;
                }
                let text = if col.id == ColumnId::Name {
                    format!("{} {}", category_icon(&rec.category), disp_name)
                } else {
                    let max_chars = ((col_w / 5.0) as usize).max(16);
                    format_column_cell(rec, col.id, max_chars)
                };
                let cell_color = if is_cut {
                    theme::TEXT_MUTED
                } else if col.id == ColumnId::Name {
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
                let galley =
                    egui::WidgetText::from(RichText::new(text).size(font_size).color(cell_color))
                        .into_galley(
                            ui,
                            Some(egui::TextWrapMode::Truncate),
                            text_rect.width().max(1.0),
                            egui::TextStyle::Body,
                        );
                let pos =
                    egui::pos2(text_rect.left(), row_rect.center().y - galley.size().y * 0.5);
                ui.painter()
                    .with_clip_rect(text_rect.intersect(clip))
                    .galley(pos, galley, cell_color);

                x += col_w + 8.0;
            }
        }

        self.finish_item_interactions(ctx, ui, idx, rec, row_rect, cb_rect, &resp, actions);
        attach_item_context_menu(&resp, rec, selected_snapshot, pinned_snapshot, actions);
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
        let show_ext = self.config.show_file_extensions;
        let show_cb = self.config.show_item_checkboxes;
        let cut_set: HashSet<String> = if self.clipboard_is_cut {
            self.clipboard_paths.iter().cloned().collect()
        } else {
            HashSet::new()
        };
        let pinned_snapshot = self.config.pinned_folders.clone();
        let selected_snapshot: Vec<String> = self.search_tabs[self.active_search_tab]
            .selected_paths
            .iter()
            .cloned()
            .collect();
        let row_height = (self.config.ui_font_size * 1.9).max(26.0);
        let col_w = 290.0;
        let cols = ((ui.available_width() / col_w).floor() as usize).max(1);
        self.last_grid_cols = cols;
        let total_items = self.search_tabs[self.active_search_tab].results.len();
        let total_rows = (total_items + cols - 1) / cols;

        let restore_y = self.search_tabs[self.active_search_tab]
            .restore_scroll_y
            .take();
        let mut scroll_bg: Option<egui::Response> = None;
        let mut scroll = egui::ScrollArea::vertical().auto_shrink([false, false]);
        if let Some(y) = restore_y {
            scroll = scroll.vertical_scroll_offset(y);
        }
        let mut out_metrics: Option<(f32, f32)> = None;
        ui.push_id("compact_list_scroll", |ui| {
            let out = scroll.show_rows(ui, row_height, total_rows, |ui, row_range| {
                scroll_bg = Some(ui.interact(
                    ui.clip_rect(),
                    ui.id().with("scroll_bg_ctx"),
                    egui::Sense::click_and_drag(),
                ));
                for row_idx in row_range {
                    ui.horizontal(|ui| {
                        for col_idx in 0..cols {
                            let idx = row_idx * cols + col_idx;
                            if idx >= total_items {
                                break;
                            }
                            let rec =
                                self.search_tabs[self.active_search_tab].results[idx].clone();
                            let is_sel = self.search_tabs[self.active_search_tab]
                                .selected_paths
                                .contains(&rec.path);
                            let is_cut = cut_set.contains(&rec.path);
                            let editing = self
                                .inline_rename
                                .as_ref()
                                .is_some_and(|(p, _)| p.eq_ignore_ascii_case(&rec.path));
                            let label = if editing {
                                String::new()
                            } else if show_cb {
                                format!(
                                    "     {} {}",
                                    category_icon(&rec.category),
                                    display_name_for(&rec, show_ext)
                                )
                            } else {
                                format!(
                                    "{} {}",
                                    category_icon(&rec.category),
                                    display_name_for(&rec, show_ext)
                                )
                            };
                            let resp = paint_aligned_cell_dimmed(
                                ui,
                                Vec2::new(col_w - 6.0, row_height),
                                label,
                                if is_sel {
                                    Some(theme::BG_SELECTED)
                                } else {
                                    None
                                },
                                Some(theme::BG_HOVER),
                                is_cut,
                            )
                            .on_hover_text(&rec.path);
                            let cell_rect = resp.rect;
                            let cb_rect = if show_cb {
                                let r = egui::Rect::from_min_size(
                                    egui::pos2(
                                        cell_rect.left() + 4.0,
                                        cell_rect.center().y - 7.0,
                                    ),
                                    Vec2::new(14.0, 14.0),
                                );
                                self.paint_item_checkbox(ui, r, is_sel, resp.hovered())
                            } else {
                                None
                            };
                            if editing {
                                let edit_rect = cell_rect.shrink2(Vec2::new(4.0, 2.0));
                                self.render_inline_rename_at(ui, edit_rect, &rec.path);
                            }
                            self.finish_item_interactions(
                                ctx,
                                ui,
                                idx,
                                &rec,
                                cell_rect,
                                cb_rect,
                                &resp,
                                &mut actions,
                            );
                            attach_item_context_menu(
                                &resp,
                                &rec,
                                &selected_snapshot,
                                &pinned_snapshot,
                                &mut actions,
                            );
                        }
                    });
                }
            });
            out_metrics = Some((out.state.offset.y, out.inner_rect.height()));
        });

        if let Some((off_y, vp_h)) = out_metrics {
            let bounds = self.selected_index().map(|i| {
                let r = i / cols;
                (r as f32 * row_height, (r + 1) as f32 * row_height)
            });
            self.apply_scroll_tracking(off_y, vp_h, bounds);
        }

        self.handle_scroll_bg_and_marquee(ctx, scroll_bg);

        if !actions.is_empty() {
            self.handle_item_actions(ctx, actions);
        }
    }

    fn ui_tiles_view(&mut self, ctx: &Context, ui: &mut egui::Ui) {
        let mut actions: Vec<ItemAction> = Vec::new();
        let mut probe_queue: Vec<FileRecord> = Vec::new();
        let show_ext = self.config.show_file_extensions;
        let cut_set: HashSet<String> = if self.clipboard_is_cut {
            self.clipboard_paths.iter().cloned().collect()
        } else {
            HashSet::new()
        };
        let pinned_snapshot = self.config.pinned_folders.clone();
        let selected_snapshot: Vec<String> = self.search_tabs[self.active_search_tab]
            .selected_paths
            .iter()
            .cloned()
            .collect();

        let tile_w = 290.0;
        let tile_h = 68.0;
        let spacing = 8.0;
        let row_step = tile_h + spacing;
        let cols = ((ui.available_width() / (tile_w + spacing)).floor() as usize).max(1);
        self.last_grid_cols = cols;
        let total_items = self.search_tabs[self.active_search_tab].results.len();
        let total_rows = (total_items + cols - 1) / cols;

        let restore_y = self.search_tabs[self.active_search_tab]
            .restore_scroll_y
            .take();
        let mut scroll_bg: Option<egui::Response> = None;
        let mut scroll = egui::ScrollArea::vertical().auto_shrink([false, false]);
        if let Some(y) = restore_y {
            scroll = scroll.vertical_scroll_offset(y);
        }
        let mut out_metrics: Option<(f32, f32)> = None;
        ui.push_id("tiles_view_scroll", |ui| {
            let out = scroll.show_rows(ui, row_step, total_rows, |ui, row_range| {
                scroll_bg = Some(ui.interact(
                    ui.clip_rect(),
                    ui.id().with("scroll_bg_ctx"),
                    egui::Sense::click_and_drag(),
                ));
                for row_idx in row_range {
                    ui.horizontal(|ui| {
                        for col_idx in 0..cols {
                            let idx = row_idx * cols + col_idx;
                            if idx >= total_items {
                                break;
                            }
                            let rec =
                                self.search_tabs[self.active_search_tab].results[idx].clone();
                            let is_sel = self.search_tabs[self.active_search_tab]
                                .selected_paths
                                .contains(&rec.path);
                            let is_cut = cut_set.contains(&rec.path);
                            self.render_tile_card(
                                ctx,
                                ui,
                                idx,
                                &rec,
                                is_sel,
                                is_cut,
                                show_ext,
                                tile_w,
                                tile_h,
                                &selected_snapshot,
                                &pinned_snapshot,
                                &mut probe_queue,
                                &mut actions,
                            );
                        }
                    });
                    ui.add_space(4.0);
                }
            });
            out_metrics = Some((out.state.offset.y, out.inner_rect.height()));
        });

        if let Some((off_y, vp_h)) = out_metrics {
            let bounds = self.selected_index().map(|i| {
                let r = i / cols;
                (r as f32 * row_step, (r + 1) as f32 * row_step)
            });
            self.apply_scroll_tracking(off_y, vp_h, bounds);
        }

        self.handle_scroll_bg_and_marquee(ctx, scroll_bg);

        for file in probe_queue {
            self.request_video_probe(&file);
        }
        if !actions.is_empty() {
            self.handle_item_actions(ctx, actions);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_tile_card(
        &mut self,
        ctx: &Context,
        ui: &mut egui::Ui,
        idx: usize,
        rec: &FileRecord,
        is_selected: bool,
        is_cut: bool,
        show_ext: bool,
        tile_w: f32,
        tile_h: f32,
        selected_snapshot: &[String],
        pinned_snapshot: &[String],
        probe_queue: &mut Vec<FileRecord>,
        actions: &mut Vec<ItemAction>,
    ) {
        let name_color = if is_cut {
            Color32::from_gray(145)
        } else {
            ui.visuals().text_color()
        };

        let (rect, resp) =
            ui.allocate_exact_size(Vec2::new(tile_w, tile_h), egui::Sense::click_and_drag());
        let resp = resp.on_hover_text(&rec.path);
        let mut cb_rect: Option<egui::Rect> = None;

        if ui.is_rect_visible(rect) {
            if is_selected {
                ui.painter().rect_filled(rect, 0.0, theme::BG_SELECTED);
                ui.painter().rect_stroke(
                    rect,
                    0.0,
                    egui::Stroke::new(1.0_f32, theme::BORDER_ACTIVE),
                );
            } else if resp.hovered() {
                ui.painter().rect_filled(rect, 0.0, theme::BG_HOVER);
            }

            if self.config.show_item_checkboxes {
                let r = egui::Rect::from_min_size(
                    egui::pos2(rect.left() + 4.0, rect.top() + 4.0),
                    Vec2::new(14.0, 14.0),
                );
                cb_rect = self.paint_item_checkbox(ui, r, is_selected, resp.hovered());
            }

            let thumb_box = egui::Rect::from_min_size(
                egui::pos2(rect.left() + 8.0, rect.top() + 10.0),
                Vec2::new(48.0, 48.0),
            );
            self.paint_small_thumb_or_icon(ui, rec, thumb_box, probe_queue);

            let text_left = thumb_box.right() + 10.0;
            let text_w = (rect.right() - text_left - 8.0).max(40.0);
            let disp_name = display_name_for(rec, show_ext);
            let type_line = friendly_type_label(rec);
            let meta_line = if rec.is_dir {
                format_timestamp(rec.modified_ts)
            } else if let Some(dur) = rec.duration_sec {
                format!("{}  •  {}", format_bytes(rec.size_bytes), format_duration(Some(dur)))
            } else {
                format_bytes(rec.size_bytes)
            };

            let title_rect =
                egui::Rect::from_min_size(egui::pos2(text_left, rect.top() + 6.0), Vec2::new(text_w, 20.0));
            if !self.render_inline_rename_at(ui, title_rect, &rec.path) {
                let clip = rect.intersect(ui.clip_rect());
                let painter = ui.painter().with_clip_rect(clip);
                let g1 = egui::WidgetText::from(RichText::new(disp_name).strong().color(name_color))
                    .into_galley(ui, Some(egui::TextWrapMode::Truncate), text_w, egui::TextStyle::Body);
                painter.galley(egui::pos2(text_left, rect.top() + 8.0), g1, name_color);
            }

            let clip = rect.intersect(ui.clip_rect());
            let painter = ui.painter().with_clip_rect(clip);
            let g2 = egui::WidgetText::from(RichText::new(type_line).small().color(Color32::LIGHT_GRAY))
                .into_galley(ui, Some(egui::TextWrapMode::Truncate), text_w, egui::TextStyle::Body);
            painter.galley(egui::pos2(text_left, rect.top() + 27.0), g2, Color32::LIGHT_GRAY);

            let g3 = egui::WidgetText::from(RichText::new(meta_line).small().color(Color32::GRAY))
                .into_galley(ui, Some(egui::TextWrapMode::Truncate), text_w, egui::TextStyle::Body);
            painter.galley(egui::pos2(text_left, rect.top() + 44.0), g3, Color32::GRAY);
        }

        self.finish_item_interactions(ctx, ui, idx, rec, rect, cb_rect, &resp, actions);
        attach_item_context_menu(&resp, rec, selected_snapshot, pinned_snapshot, actions);
    }

    fn ui_content_view(&mut self, ctx: &Context, ui: &mut egui::Ui) {
        let mut actions: Vec<ItemAction> = Vec::new();
        let mut probe_queue: Vec<FileRecord> = Vec::new();
        let show_ext = self.config.show_file_extensions;
        let show_cb = self.config.show_item_checkboxes;
        let cut_set: HashSet<String> = if self.clipboard_is_cut {
            self.clipboard_paths.iter().cloned().collect()
        } else {
            HashSet::new()
        };
        let pinned_snapshot = self.config.pinned_folders.clone();
        let selected_snapshot: Vec<String> = self.search_tabs[self.active_search_tab]
            .selected_paths
            .iter()
            .cloned()
            .collect();

        self.last_grid_cols = 1;
        let row_h = 56.0;
        let total_items = self.search_tabs[self.active_search_tab].results.len();

        let restore_y = self.search_tabs[self.active_search_tab]
            .restore_scroll_y
            .take();
        let mut scroll_bg: Option<egui::Response> = None;
        let mut scroll = egui::ScrollArea::vertical().auto_shrink([false, false]);
        if let Some(y) = restore_y {
            scroll = scroll.vertical_scroll_offset(y);
        }
        let mut out_metrics: Option<(f32, f32)> = None;
        ui.push_id("content_view_scroll", |ui| {
            let out = scroll.show_rows(ui, row_h, total_items, |ui, row_range| {
                scroll_bg = Some(ui.interact(
                    ui.clip_rect(),
                    ui.id().with("scroll_bg_ctx"),
                    egui::Sense::click_and_drag(),
                ));
                ui.spacing_mut().item_spacing.y = 0.0;
                let full_w = ui.available_width().max(420.0);
                for idx in row_range {
                    let rec = self.search_tabs[self.active_search_tab].results[idx].clone();
                    let is_sel = self.search_tabs[self.active_search_tab]
                        .selected_paths
                        .contains(&rec.path);
                    let is_cut = cut_set.contains(&rec.path);

                    let (rect, resp) = ui.allocate_exact_size(
                        Vec2::new(full_w, row_h),
                        egui::Sense::click_and_drag(),
                    );
                    let resp = resp.on_hover_text(&rec.path);
                    let mut cb_rect: Option<egui::Rect> = None;

                    if ui.is_rect_visible(rect) {
                        if is_sel {
                            ui.painter().rect_filled(
                                rect,
                                0.0,
                                theme::BG_SELECTED,
                            );
                        } else if resp.hovered() {
                            ui.painter().rect_filled(
                                rect,
                                0.0,
                                theme::BG_HOVER,
                            );
                        }

                        let cb_shift = if show_cb {
                            let r = egui::Rect::from_min_size(
                                egui::pos2(rect.left() + 6.0, rect.center().y - 7.0),
                                Vec2::new(14.0, 14.0),
                            );
                            cb_rect = self.paint_item_checkbox(ui, r, is_sel, resp.hovered());
                            18.0
                        } else {
                            0.0
                        };

                        let thumb_box = egui::Rect::from_min_size(
                            egui::pos2(rect.left() + 8.0 + cb_shift, rect.top() + 6.0),
                            Vec2::new(44.0, 44.0),
                        );
                        self.paint_small_thumb_or_icon(ui, &rec, thumb_box, &mut probe_queue);

                        let right_meta_w = 240.0;
                        let left_x = thumb_box.right() + 12.0;
                        let name_w = (rect.right() - left_x - right_meta_w - 16.0).max(120.0);
                        let name_color = if is_cut {
                            Color32::from_gray(145)
                        } else {
                            ui.visuals().text_color()
                        };
                        let disp_name = display_name_for(&rec, show_ext);
                        let name_edit_rect = egui::Rect::from_min_size(
                            egui::pos2(left_x, rect.top() + 6.0),
                            Vec2::new(name_w, 20.0),
                        );
                        if !self.render_inline_rename_at(ui, name_edit_rect, &rec.path) {
                            let clip = rect.intersect(ui.clip_rect());
                            let painter = ui.painter().with_clip_rect(clip);
                            let g_name = egui::WidgetText::from(
                                RichText::new(disp_name).strong().color(name_color),
                            )
                            .into_galley(
                                ui,
                                Some(egui::TextWrapMode::Truncate),
                                name_w,
                                egui::TextStyle::Body,
                            );
                            painter.galley(egui::pos2(left_x, rect.top() + 8.0), g_name, name_color);
                        }

                        let clip = rect.intersect(ui.clip_rect());
                        let painter = ui.painter().with_clip_rect(clip);
                        let sub_info = if rec.is_dir {
                            rec.parent_dir.clone()
                        } else {
                            format!("{}  •  {}", friendly_type_label(&rec), rec.parent_dir)
                        };
                        let g_sub = egui::WidgetText::from(
                            RichText::new(sub_info).small().color(Color32::GRAY),
                        )
                        .into_galley(
                            ui,
                            Some(egui::TextWrapMode::Truncate),
                            name_w,
                            egui::TextStyle::Body,
                        );
                        painter.galley(
                            egui::pos2(left_x, rect.top() + 29.0),
                            g_sub,
                            Color32::GRAY,
                        );

                        let meta_x = (rect.right() - right_meta_w).max(left_x + 40.0);
                        let date_txt = format!("Date modified: {}", format_timestamp(rec.modified_ts));
                        let g_date = egui::WidgetText::from(
                            RichText::new(date_txt).small().color(Color32::LIGHT_GRAY),
                        )
                        .into_galley(
                            ui,
                            Some(egui::TextWrapMode::Truncate),
                            right_meta_w - 10.0,
                            egui::TextStyle::Body,
                        );
                        painter.galley(
                            egui::pos2(meta_x, rect.top() + 10.0),
                            g_date,
                            Color32::LIGHT_GRAY,
                        );

                        let size_txt = if rec.is_dir {
                            String::new()
                        } else if rec.duration_sec.is_some() {
                            format!(
                                "Size: {}  •  Length: {}",
                                format_bytes(rec.size_bytes),
                                format_duration(rec.duration_sec)
                            )
                        } else {
                            format!("Size: {}", format_bytes(rec.size_bytes))
                        };
                        if !size_txt.is_empty() {
                            let g_size = egui::WidgetText::from(
                                RichText::new(size_txt).small().color(Color32::GRAY),
                            )
                            .into_galley(
                                ui,
                                Some(egui::TextWrapMode::Truncate),
                                right_meta_w - 10.0,
                                egui::TextStyle::Body,
                            );
                            painter.galley(
                                egui::pos2(meta_x, rect.top() + 29.0),
                                g_size,
                                Color32::GRAY,
                            );
                        }
                    }

                    self.finish_item_interactions(ctx, ui, idx, &rec, rect, cb_rect, &resp, &mut actions);
                    attach_item_context_menu(
                        &resp,
                        &rec,
                        &selected_snapshot,
                        &pinned_snapshot,
                        &mut actions,
                    );
                }
            });
            out_metrics = Some((out.state.offset.y, out.inner_rect.height()));
        });

        if let Some((off_y, vp_h)) = out_metrics {
            let bounds = self
                .selected_index()
                .map(|i| (i as f32 * row_h, (i + 1) as f32 * row_h));
            self.apply_scroll_tracking(off_y, vp_h, bounds);
        }

        self.handle_scroll_bg_and_marquee(ctx, scroll_bg);

        for file in probe_queue {
            self.request_video_probe(&file);
        }
        if !actions.is_empty() {
            self.handle_item_actions(ctx, actions);
        }
    }

    fn paint_small_thumb_or_icon(
        &mut self,
        ui: &mut egui::Ui,
        rec: &FileRecord,
        thumb_box: egui::Rect,
        probe_queue: &mut Vec<FileRecord>,
    ) {
        let preview_path = if rec.category == "video" {
            if rec.thumb_path.is_none()
                && probe_queue.len() < 3
                && rec.id > 0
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

        if let Some(p) = preview_path {
            if let Some(tex) = self.get_or_load_thumb(&p, 128) {
                let sz = fit_aspect(tex.size_vec2(), thumb_box.size());
                let img_rect = egui::Rect::from_center_size(thumb_box.center(), sz);
                ui.painter().image(
                    tex.id(),
                    img_rect,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
                return;
            }
        }

        crate::art::paint_item(ui, thumb_box, &rec.name, &rec.ext, &rec.category, rec.is_dir, Color32::WHITE);
    }

    fn ui_icon_grid_view(&mut self, ctx: &Context, ui: &mut egui::Ui) {
        {
            let tab = &self.search_tabs[self.active_search_tab];
            crate::anim::mark_location(ctx, &format!("{:?}", tab.location));
        }
        let (base_w, base_h, base_thumb_h) = self.config.view_mode.base_card_dims();
        let scale = self.config.thumb_scale.clamp(0.55, 2.2);
        let card_w = (base_w * scale).clamp(105.0, 520.0);
        let card_h = (base_h * scale).clamp(96.0, 420.0);
        let thumb_h = (base_thumb_h * scale).clamp(48.0, 320.0);
        let spacing = 8.0;
        let row_step = card_h + spacing;
        let cols = ((ui.available_width() / (card_w + spacing)).floor() as usize).max(1);
        self.last_grid_cols = cols;

        let mut actions: Vec<ItemAction> = Vec::new();
        let mut probe_queue: Vec<FileRecord> = Vec::new();
        let show_ext = self.config.show_file_extensions;
        let cut_set: HashSet<String> = if self.clipboard_is_cut {
            self.clipboard_paths.iter().cloned().collect()
        } else {
            HashSet::new()
        };
        let pinned_snapshot = self.config.pinned_folders.clone();
        let selected_snapshot: Vec<String> = self.search_tabs[self.active_search_tab]
            .selected_paths
            .iter()
            .cloned()
            .collect();

        let restore_y = self.search_tabs[self.active_search_tab]
            .restore_scroll_y
            .take();
        let mut scroll_bg: Option<egui::Response> = None;
        let mut out_metrics: Option<(f32, f32)> = None;

        if self.config.group_by == GroupBy::None {
            let total_items = self.search_tabs[self.active_search_tab].results.len();
            let total_rows = (total_items + cols - 1) / cols;

            ui.push_id("icon_grid_flat", |ui| {
                let mut scroll = egui::ScrollArea::vertical().auto_shrink([false, false]);
                if let Some(y) = restore_y {
                    scroll = scroll.vertical_scroll_offset(y);
                }
                let out = scroll.show_rows(ui, row_step, total_rows, |ui, row_range| {
                    scroll_bg = Some(ui.interact(
                        ui.clip_rect(),
                        ui.id().with("scroll_bg_ctx"),
                        egui::Sense::click_and_drag(),
                    ));
                    for row_idx in row_range {
                        ui.horizontal(|ui| {
                            for col_idx in 0..cols {
                                let idx = row_idx * cols + col_idx;
                                if idx >= total_items {
                                    break;
                                }
                                let rec =
                                    self.search_tabs[self.active_search_tab].results[idx].clone();
                                let is_sel = self.search_tabs[self.active_search_tab]
                                    .selected_paths
                                    .contains(&rec.path);
                                let is_cut = cut_set.contains(&rec.path);
                                self.render_icon_card(
                                    ctx,
                                    ui,
                                    idx,
                                    &rec,
                                    is_sel,
                                    is_cut,
                                    show_ext,
                                    card_w,
                                    card_h,
                                    thumb_h,
                                    &selected_snapshot,
                                    &pinned_snapshot,
                                    &mut probe_queue,
                                    &mut actions,
                                );
                            }
                        });
                        ui.add_space(4.0);
                    }
                });
                out_metrics = Some((out.state.offset.y, out.inner_rect.height()));
            });
        } else {
            let groups = group_results(
                &self.search_tabs[self.active_search_tab].results,
                self.config.group_by,
            );
            ui.push_id("icon_grid_grouped", |ui| {
                let mut scroll = egui::ScrollArea::vertical().auto_shrink([false, false]);
                if let Some(y) = restore_y {
                    scroll = scroll.vertical_scroll_offset(y);
                }
                let out = scroll.show(ui, |ui| {
                    scroll_bg = Some(ui.interact(
                        ui.clip_rect(),
                        ui.id().with("scroll_bg_ctx"),
                        egui::Sense::click_and_drag(),
                    ));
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
                                            let is_sel = self.search_tabs[self.active_search_tab]
                                                .selected_paths
                                                .contains(&rec.path);
                                            let is_cut = cut_set.contains(&rec.path);
                                            self.render_icon_card(
                                                ctx,
                                                ui,
                                                idx,
                                                &rec,
                                                is_sel,
                                                is_cut,
                                                show_ext,
                                                card_w,
                                                card_h,
                                                thumb_h,
                                                &selected_snapshot,
                                                &pinned_snapshot,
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
                out_metrics = Some((out.state.offset.y, out.inner_rect.height()));
            });
        }

        if let Some((off_y, vp_h)) = out_metrics {
            let bounds = if self.config.group_by == GroupBy::None {
                self.selected_index().map(|i| {
                    let r = i / cols;
                    (r as f32 * row_step, (r + 1) as f32 * row_step)
                })
            } else {
                None
            };
            self.apply_scroll_tracking(off_y, vp_h, bounds);
        }

        self.handle_scroll_bg_and_marquee(ctx, scroll_bg);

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
        idx: usize,
        rec: &FileRecord,
        is_selected: bool,
        is_cut: bool,
        show_ext: bool,
        card_w: f32,
        card_h: f32,
        thumb_h: f32,
        selected_snapshot: &[String],
        pinned_snapshot: &[String],
        probe_queue: &mut Vec<FileRecord>,
        actions: &mut Vec<ItemAction>,
    ) {
        let (card_rect, card_resp) =
            ui.allocate_exact_size(Vec2::new(card_w, card_h), egui::Sense::click_and_drag());
        let card_resp = card_resp.on_hover_text(&rec.path);
        let mut cb_rect: Option<egui::Rect> = None;

        let anim_cfg = self.config.anim.clone();
        let anim_id = egui::Id::new(("card_anim", &rec.path));
        let hover_t = crate::anim::fade(ctx, anim_id.with("hv"), card_resp.hovered(), anim_cfg.hover_fade, &anim_cfg, 0.14);
        let grow_t = if anim_cfg.on(anim_cfg.hover_grow) {
            crate::anim::fade(ctx, anim_id.with("gr"), card_resp.hovered(), true, &anim_cfg, 0.16)
        } else {
            0.0
        };
        let sel_t = crate::anim::fade(ctx, anim_id.with("sel"), is_selected, anim_cfg.select_glow, &anim_cfg, 0.22);
        let sheen_t = if anim_cfg.on(anim_cfg.sheen) {
            ctx.animate_bool_with_time(anim_id.with("sh"), card_resp.hovered(), 0.6 / anim_cfg.speed.clamp(0.25, 4.0))
        } else {
            0.0
        };
        if card_resp.clicked() || card_resp.secondary_clicked() {
            if let Some(p) = card_resp.interact_pointer_pos() {
                crate::anim::ripple_start(ctx, anim_id, p);
            }
        }
        let reveal_t = crate::anim::cascade_t(ctx, idx, &anim_cfg);

        if ui.is_rect_visible(card_rect) {
            if sel_t > 0.0 {
                ui.painter().rect_filled(card_rect, 0.0, theme::BG_SELECTED.gamma_multiply(sel_t));
                if anim_cfg.on(anim_cfg.select_glow) {
                    crate::anim::paint_glow(ui, card_rect, sel_t);
                } else {
                    ui.painter().rect_stroke(card_rect, 0.0, egui::Stroke::new(1.0_f32, theme::ACCENT));
                }
            }
            if !is_selected && hover_t > 0.0 {
                ui.painter().rect_filled(card_rect, 0.0, theme::BG_HOVER.gamma_multiply(hover_t));
            }

            if self.config.show_item_checkboxes {
                let r = egui::Rect::from_min_size(
                    egui::pos2(card_rect.left() + 6.0, card_rect.top() + 6.0),
                    Vec2::new(14.0, 14.0),
                );
                cb_rect = self.paint_item_checkbox(ui, r, is_selected, card_resp.hovered());
            }

            let inner = card_rect.shrink(6.0);
            let thumb_box = egui::Rect::from_min_size(
                inner.min,
                Vec2::new(inner.width(), thumb_h),
            );
            // Hover grow: the icon swells a little toward the card edge.
            let thumb_box = thumb_box.expand(grow_t * thumb_h * 0.04);

            let preview_path = if rec.category == "video" {
                if rec.thumb_path.is_none()
                    && probe_queue.len() < 3
                    && rec.id > 0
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

            let thumb_cap = (card_w.max(thumb_h) as u32).clamp(128, 512);
            let mut painted_thumb = false;
            if let Some(p) = preview_path {
                if let Some(tex) = self.get_or_load_thumb(&p, thumb_cap) {
                    let img_size = fit_aspect(tex.size_vec2(), thumb_box.size());
                    let img_rect = egui::Rect::from_center_size(thumb_box.center(), img_size);
                    let tint = if is_cut {
                        Color32::from_rgba_unmultiplied(255, 255, 255, 140)
                    } else {
                        Color32::WHITE
                    };
                    ui.painter().image(
                        tex.id(),
                        img_rect,
                        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                        tint,
                    );
                    painted_thumb = true;
                }
            }

            if !painted_thumb {
                // The icon fills the whole thumbnail area: bigger view = bigger icon.
                let tint = if is_cut {
                    Color32::from_rgba_unmultiplied(255, 255, 255, 140)
                } else {
                    Color32::WHITE
                };
                crate::art::paint_item(ui, thumb_box, &rec.name, &rec.ext, &rec.category, rec.is_dir, tint);
            }

            crate::anim::paint_sheen(ui, thumb_box, sheen_t);

            // Video duration badge overlay
            if let Some(dur) = rec.duration_sec {
                let dur_str = format_duration(Some(dur));
                let dur_galley = egui::WidgetText::from(
                    RichText::new(dur_str).small().color(Color32::WHITE),
                )
                .into_galley(
                    ui,
                    Some(egui::TextWrapMode::Extend),
                    thumb_box.width(),
                    egui::TextStyle::Body,
                );
                let pill_size = dur_galley.size() + Vec2::new(8.0, 4.0);
                let pill_rect = egui::Rect::from_min_size(
                    egui::pos2(
                        thumb_box.right() - pill_size.x - 4.0,
                        thumb_box.bottom() - pill_size.y - 4.0,
                    ),
                    pill_size,
                );
                ui.painter().rect_filled(
                    pill_rect,
                    0.0,
                    Color32::from_rgba_unmultiplied(12, 14, 18, 210),
                );
                ui.painter().galley(
                    pill_rect.min + Vec2::new(4.0, 2.0),
                    dur_galley,
                    Color32::WHITE,
                );
            }

            // Clean two-line wrapped filename (no extra clutter lines)
            let name_top = thumb_box.bottom() + 4.0;
            let name_rect = egui::Rect::from_min_max(
                egui::pos2(inner.left(), name_top),
                egui::pos2(inner.right(), inner.bottom().max(name_top + 16.0)),
            );
            if !self.render_inline_rename_at(
                ui,
                egui::Rect::from_min_size(egui::pos2(inner.left(), name_top), Vec2::new(inner.width(), 22.0)),
                &rec.path,
            ) {
                let name_color = if is_cut {
                    Color32::from_gray(145)
                } else {
                    ui.visuals().text_color()
                };
                let disp_name = display_name_for(rec, show_ext);
                let name_galley = egui::WidgetText::from(
                    RichText::new(disp_name).strong().small().color(name_color),
                )
                .into_galley(
                    ui,
                    Some(egui::TextWrapMode::Wrap),
                    inner.width(),
                    egui::TextStyle::Body,
                );
                let name_clip_rect = name_rect.intersect(ui.clip_rect());
                ui.painter()
                    .with_clip_rect(name_clip_rect)
                    .galley(egui::pos2(inner.left(), name_top), name_galley, name_color);
            }
        }

        self.finish_item_interactions(
            ctx,
            ui,
            idx,
            rec,
            card_rect,
            cb_rect,
            &card_resp,
            actions,
        );
        crate::anim::paint_ripple(ui, anim_id, card_rect, &anim_cfg);
        crate::anim::paint_reveal(ui, card_rect.expand(1.0), reveal_t, theme::BG_BASE);
        attach_item_context_menu(&card_resp, rec, selected_snapshot, pinned_snapshot, actions);
    }

    /// Selected folders that need a size. Items inside another selected folder are left out,
    /// so nothing is counted twice.
    fn size_targets(&self, selected: &[FileRecord]) -> (Vec<Wanted>, i64) {
        let folders: HashSet<String> = selected
            .iter()
            .filter(|r| r.is_dir)
            .map(|r| r.path.to_lowercase())
            .collect();
        let nested = |path: &str| {
            Path::new(&path.to_lowercase())
                .ancestors()
                .skip(1)
                .any(|a| folders.contains(a.to_string_lossy().as_ref()))
        };
        let mut wanted = Vec::new();
        let mut file_bytes = 0i64;
        for r in selected.iter().filter(|r| !nested(&r.path)) {
            if r.is_dir {
                wanted.push(Wanted {
                    path: r.path.clone(),
                    archive: is_archive_path(&self.config.drives, &r.path),
                });
            } else {
                file_bytes += r.size_bytes;
            }
        }
        (wanted, file_bytes)
    }

    fn ui_preview_pane(&mut self, ctx: &Context, ui: &mut egui::Ui) {
        let tab = &self.search_tabs[self.active_search_tab];
        let on_this_pc = tab.location == TabLocation::ThisPc && !tab.is_searching();
        let (wanted, selected_file_bytes) = if on_this_pc {
            (Vec::new(), 0)
        } else {
            self.size_targets(&self.selected_records())
        };
        if let Some(note) = self.folder_sizes.update(
            wanted.clone(),
            &self.config.db_path(),
            &self.config.ignored_folder_names,
        ) {
            self.status_line = note;
        }
        if self.folder_sizes.needs_repaint() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }

        // If on This PC and a drive or known folder is selected, preview its details
        let tab = &self.search_tabs[self.active_search_tab];
        if tab.location == TabLocation::ThisPc && !tab.is_searching() {
            if let Some(ref drv_root) = self.selected_drive_root.clone() {
                if let Some(drv) = self
                    .system_drives
                    .iter()
                    .find(|d| d.root_path.eq_ignore_ascii_case(drv_root))
                    .cloned()
                {
                    ui.label(RichText::new(drv.kind.icon()).size(38.0));
                    ui.heading(drv.display_name());
                    ui.add_space(6.0);
                    egui::Grid::new("preview_drive_grid")
                        .num_columns(2)
                        .spacing([12.0, 4.0])
                        .show(ui, |ui| {
                            ui.label(RichText::new("Path:").strong());
                            crate::ui_icons::copy_menu(&ui.label(&drv.root_path), &[("path", &drv.root_path)]);
                            ui.end_row();
                            ui.label(RichText::new("Type:").strong());
                            ui.label(drv.kind.default_label());
                            ui.end_row();
                            if drv.is_ready && drv.total_bytes > 0 {
                                ui.label(RichText::new("Used:").strong());
                                ui.label(format_bytes(drv.used_bytes() as i64));
                                ui.end_row();
                                ui.label(RichText::new("Free:").strong());
                                ui.label(format_bytes(drv.free_bytes as i64));
                                ui.end_row();
                                ui.label(RichText::new("Capacity:").strong());
                                ui.label(format_bytes(drv.total_bytes as i64));
                                ui.end_row();
                            }
                        });
                    ui.add_space(10.0);
                    if crate::ui_icons::button(ui, crate::ui_icons::Icon::Open, "Open drive", true).clicked() {
                        self.navigate_active_tab(TabLocation::Folder(drv.root_path), true);
                    }
                    return;
                }
            }
            ui.add_space(24.0);
            ui.label(
                RichText::new("Click a drive or double-click to browse its folders and files.")
                    .color(Color32::GRAY),
            );
            return;
        }

        let selected_recs = self.selected_records();
        if selected_recs.is_empty() {
            ui.add_space(30.0);
            ui.label(
                RichText::new(
                    "Click any file, folder, or video (or use ↑/↓ arrow keys) to see its preview and details.",
                )
                .color(Color32::GRAY),
            );
            return;
        }

        if selected_recs.len() > 1 {
            let folder_count = selected_recs.iter().filter(|r| r.is_dir).count();
            let file_count = selected_recs.len() - folder_count;

            ui.heading(format!("{} items selected", selected_recs.len()));
            ui.add_space(6.0);
            ui.label(format!(
                "{} file(s), {} folder(s)",
                file_count, folder_count
            ));
            ui_total_size(ui, &self.folder_sizes, &wanted, selected_file_bytes);
            ui.add_space(10.0);

            let paths: Vec<String> = selected_recs.iter().map(|r| r.path.clone()).collect();
            let mut actions: Vec<ItemAction> = Vec::new();
            ui.horizontal_wrapped(|ui| {
                if crate::ui_icons::button(ui, crate::ui_icons::Icon::Copy, "Copy (Ctrl+C)", true).clicked() {
                    actions.push(ItemAction::CopyFiles(paths.clone()));
                }
                if crate::ui_icons::button(ui, crate::ui_icons::Icon::Cut, "Cut (Ctrl+X)", true).clicked() {
                    actions.push(ItemAction::CutFiles(paths.clone()));
                }
                if crate::ui_icons::button(ui, crate::ui_icons::Icon::Delete, "Move to Recycle Bin (Del)", true).clicked() {
                    actions.push(ItemAction::Trash(paths));
                }
                let can_refresh = !wanted.is_empty() && !self.folder_sizes.is_refreshing();
                let tip = size_refresh_tip(&wanted);
                if crate::ui_icons::button(ui, crate::ui_icons::Icon::Refresh, tip, can_refresh).clicked() {
                    self.folder_sizes.refresh_selection();
                    ctx.request_repaint();
                }
            });
            if !actions.is_empty() {
                self.handle_item_actions(ctx, actions);
            }
            return;
        }

        let rec = selected_recs[0].clone();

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
            if let Some(tex) = self.get_or_load_thumb(&p, 640) {
                let sz = fit_aspect(tex.size_vec2(), max_size);
                ui.image(egui::load::SizedTexture::new(tex.id(), sz));
            } else if self.pending_thumbs.contains(&p) {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Loading preview...");
                });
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
            } else if rec.id > 0 && ui.button("Grab Preview Frame Now").clicked() {
                self.request_video_probe(&rec);
            } else if rec.id <= 0 {
                ui.label(
                    RichText::new("Scan this drive in Drives & Settings to cache video previews.")
                        .small()
                        .color(Color32::GRAY),
                );
            }
        } else if !rec.is_dir && is_text_previewable(&rec.ext) {
            ui.label(
                RichText::new(format!("{}  {}", category_icon(&rec.category), friendly_type_label(&rec)))
                    .size(15.0)
                    .color(Color32::LIGHT_GRAY),
            );
            let cached = match &self.text_preview_cache {
                Some((p, text, trunc)) if p.eq_ignore_ascii_case(&rec.path) => {
                    Some((text.clone(), *trunc))
                }
                _ => {
                    let loaded = read_text_preview(Path::new(&rec.path), 32 * 1024);
                    if let Some((ref t, trunc)) = loaded {
                        self.text_preview_cache = Some((rec.path.clone(), t.clone(), trunc));
                    }
                    loaded
                }
            };
            if let Some((text, truncated)) = cached {
                ui.add_space(4.0);
                egui::Frame::none()
                    .fill(theme::BG_SURFACE)
                    .stroke(egui::Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
                    .inner_margin(egui::Margin::same(6.0))
                    .rounding(0.0)
                    .show(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt(("text_preview_scroll", &rec.path))
                            .max_height(210.0)
                            .show(ui, |ui| {
                                let body = ui.add(
                                    egui::Label::new(
                                        RichText::new(&text)
                                            .monospace()
                                            .size(11.5)
                                            .color(theme::TEXT_PRIMARY),
                                    )
                                    .wrap(),
                                );
                                crate::ui_icons::copy_menu(&body, &[("shown text", &text)]);
                            });
                    });
                if truncated {
                    ui.label(
                        RichText::new("(preview truncated at 32 KB)")
                            .small()
                            .color(theme::TEXT_MUTED),
                    );
                }
            }
        } else {
            ui.label(
                RichText::new(format!("{}  {}", category_icon(&rec.category), friendly_type_label(&rec)))
                    .size(16.0)
                    .color(Color32::LIGHT_GRAY),
            );
        }

        ui.add_space(8.0);
        crate::ui_icons::copy_menu(
            &ui.label(RichText::new(&rec.name).strong().size(15.0)),
            &[("name", &rec.name), ("full path", &rec.path)],
        );
        ui.add_space(4.0);

        egui::Grid::new("preview_meta_grid")
            .num_columns(2)
            .spacing([12.0, 4.0])
            .show(ui, |ui| {
                ui.label(RichText::new("Drive:").strong());
                ui.label(&rec.drive);
                ui.end_row();

                ui.label(RichText::new("Type:").strong());
                ui.label(friendly_type_label(&rec));
                ui.end_row();

                if !rec.is_dir {
                    ui.label(RichText::new("Size:").strong());
                    ui.label(format_bytes(rec.size_bytes));
                    ui.end_row();
                } else if let Some(folder) = wanted.first() {
                    ui_folder_size_rows(ui, &self.folder_sizes, folder);
                }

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

        if let Some(folder) = wanted.first().filter(|_| rec.is_dir) {
            ui_folder_size_notes(ui, &self.folder_sizes, folder);
        }

        ui.add_space(6.0);
        ui.label(RichText::new("Folder:").strong());
        crate::ui_icons::copy_menu(
            &ui.label(RichText::new(&rec.parent_dir).small().color(Color32::LIGHT_GRAY)),
            &[("folder path", &rec.parent_dir), ("full path", &rec.path)],
        );

        ui.add_space(10.0);
        let mut actions: Vec<ItemAction> = Vec::new();
        ui.horizontal_wrapped(|ui| {
            if crate::ui_icons::button(ui, crate::ui_icons::Icon::Open, "Open (Enter)", true).clicked() {
                actions.push(ItemAction::Open(rec.clone()));
            }
            if crate::ui_icons::button(ui, crate::ui_icons::Icon::Reveal, "Show in Windows Explorer", true).clicked() {
                actions.push(ItemAction::RevealInExplorer(rec.path.clone()));
            }
            if crate::ui_icons::button(ui, crate::ui_icons::Icon::Rename, "Rename (F2)", true).clicked() {
                actions.push(ItemAction::BeginRename(rec.clone()));
            }
            if crate::ui_icons::button(ui, crate::ui_icons::Icon::Info, "Properties (Alt+Enter)", true).clicked() {
                actions.push(ItemAction::OpenProperties(rec.path.clone()));
            }
            if rec.is_dir {
                if crate::ui_icons::button(ui, crate::ui_icons::Icon::NewTab, "Open in new tab", true).clicked() {
                    actions.push(ItemAction::OpenFolderInNewTab(rec.path.clone()));
                }
                let can_refresh = !self.folder_sizes.is_refreshing();
                let tip = size_refresh_tip(&wanted);
                if crate::ui_icons::button(ui, crate::ui_icons::Icon::Refresh, tip, can_refresh).clicked() {
                    self.folder_sizes.refresh_selection();
                    ctx.request_repaint();
                }
            } else if crate::ui_icons::button(ui, crate::ui_icons::Icon::NewTab, "Open its folder in a new tab", true).clicked() {
                actions.push(ItemAction::OpenFolderInNewTab(rec.parent_dir.clone()));
            }
            if rec.category == "video" && rec.id > 0 && crate::ui_icons::button(ui, crate::ui_icons::Icon::Refresh, "Refresh preview frame", true).clicked() {
                actions.push(ItemAction::RefreshVideoFrame(rec.clone()));
            }
            if crate::ui_icons::button(ui, crate::ui_icons::Icon::Delete, "Move to Recycle Bin (Del)", true).clicked() {
                actions.push(ItemAction::Trash(vec![rec.path.clone()]));
            }
        });

        if !actions.is_empty() {
            self.handle_item_actions(ctx, actions);
        }
    }

    fn ui_transfer_conflict_modal(&mut self, ctx: &Context) {
        let Some(mut state) = self.transfer_conflict.take() else {
            return;
        };
        let Some(conflict_path) = state.conflicts.get(state.current_idx).cloned() else {
            self.transfer_cancel.store(false, AtomicOrdering::Relaxed);
            run_file_transfer_in_background(
                state.sources,
                std::path::PathBuf::from(&state.dest_dir),
                state.is_cut,
                state.resolutions,
                self.transfer_cancel.clone(),
                self.config.db_path(),
                self.bg_tx.clone(),
            );
            return;
        };

        let mut open = true;
        let mut chosen: Option<ConflictResolution> = None;
        let mut cancel_all = false;
        let total = state.conflicts.len();
        let idx_num = state.current_idx + 1;
        let fname = Path::new(&conflict_path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&conflict_path);

        egui::Window::new("Replace or Skip Files")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(430.0)
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(format!(
                        "Conflict {} of {} in '{}'",
                        idx_num, total, state.dest_dir
                    ))
                    .small()
                    .color(theme::TEXT_SECONDARY),
                );
                ui.add_space(6.0);
                ui.label(RichText::new(format!(
                    "The destination already has a file or folder named \"{}\".",
                    fname
                )).strong());
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.button("✔ Replace the file in the destination").clicked() {
                        chosen = Some(ConflictResolution::Replace);
                    }
                });
                ui.horizontal(|ui| {
                    if ui.button("⏭ Skip this file").clicked() {
                        chosen = Some(ConflictResolution::Skip);
                    }
                    if ui.button("📄 Keep both (auto-rename)").clicked() {
                        chosen = Some(ConflictResolution::KeepBoth);
                    }
                });
                ui.add_space(6.0);
                if total > idx_num {
                    ui.checkbox(&mut state.apply_all, "Do this for all remaining conflicts");
                }
                ui.add_space(6.0);
                if ui.button("Cancel Transfer").clicked() {
                    cancel_all = true;
                }
            });

        if cancel_all || !open {
            self.status_line = "File transfer cancelled.".to_string();
            return;
        }
        if let Some(res) = chosen {
            if state.apply_all {
                for rem in state.conflicts.iter().skip(state.current_idx) {
                    state.resolutions.insert(rem.clone(), res);
                }
                state.current_idx = state.conflicts.len();
            } else {
                state.resolutions.insert(conflict_path, res);
                state.current_idx += 1;
            }
            if state.current_idx >= state.conflicts.len() {
                self.transfer_cancel.store(false, AtomicOrdering::Relaxed);
                run_file_transfer_in_background(
                    state.sources,
                    std::path::PathBuf::from(&state.dest_dir),
                    state.is_cut,
                    state.resolutions,
                    self.transfer_cancel.clone(),
                    self.config.db_path(),
                    self.bg_tx.clone(),
                );
                return;
            }
        }
        self.transfer_conflict = Some(state);
    }

    fn ui_transfer_progress_window(&mut self, ctx: &Context) {
        let Some(ref prog) = self.active_transfer else {
            return;
        };
        let title = format!("{} items…", prog.op_label);
        let frac = if prog.bytes_total > 0 {
            (prog.bytes_done as f32 / prog.bytes_total as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let mb_s = prog.bytes_per_sec / 1_048_576.0;
        let mut cancel_clicked = false;
        egui::Window::new(title)
            .collapsible(false)
            .resizable(false)
            .default_width(390.0)
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(format!(
                        "{} ({} / {})  •  {:.1} MB/s",
                        prog.current_name,
                        prog.items_done,
                        prog.items_total.max(1),
                        mb_s
                    ))
                    .small(),
                );
                ui.add_space(6.0);
                ui.add(
                    egui::ProgressBar::new(frac)
                        .text(format!(
                            "{} / {}",
                            format_bytes(prog.bytes_done as i64),
                            format_bytes(prog.bytes_total as i64)
                        ))
                        .animate(true),
                );
                ui.add_space(6.0);
                if ui.button("Cancel").clicked() {
                    cancel_clicked = true;
                }
            });
        if cancel_clicked {
            self.transfer_cancel.store(true, AtomicOrdering::Relaxed);
            self.status_line = "Cancelling file transfer…".to_string();
        }
    }

    fn render_inline_rename_at(&mut self, ui: &mut egui::Ui, rect: egui::Rect, item_path: &str) -> bool {
        let Some((ref target_path, _)) = self.inline_rename else {
            return false;
        };
        if !target_path.eq_ignore_ascii_case(item_path) {
            return false;
        }
        let Some((old_path, mut buf)) = self.inline_rename.take() else {
            return false;
        };
        let just_focused = self.inline_rename_focus;
        let te_id = ui.make_persistent_id(("inline_rename_te", &old_path));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        let output = egui::TextEdit::singleline(&mut buf)
            .id(te_id)
            .desired_width(rect.width().max(40.0))
            .show(&mut child);
        crate::ui_icons::text_menu(&output.response, &mut buf);
        if just_focused {
            output.response.request_focus();
            let stem_chars = Path::new(&old_path)
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|_| !Path::new(&old_path).is_dir())
                .map(|s| s.chars().count())
                .unwrap_or_else(|| buf.chars().count());
            let mut state = output.state;
            state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                egui::text::CCursor::new(stem_chars),
            )));
            state.store(ui.ctx(), te_id);
            self.inline_rename_focus = false;
        }
        let enter_pressed = ui.input(|i| i.key_pressed(egui::Key::Enter));
        let esc_pressed = ui.input(|i| i.key_pressed(egui::Key::Escape));
        if esc_pressed {
            return true;
        }
        if enter_pressed
            || (!just_focused && output.response.lost_focus() && !output.response.context_menu_opened())
        {
            self.commit_inline_rename(&old_path, &buf, true);
            return true;
        }
        self.inline_rename = Some((old_path, buf));
        true
    }

    fn handle_scroll_bg_and_marquee(
        &mut self,
        ctx: &Context,
        scroll_bg: Option<egui::Response>,
    ) {
        if let Some(ref bg) = scroll_bg {
            if bg.drag_started()
                && self.dragging_paths.is_none()
                && !ctx.input(|i| i.modifiers.alt)
            {
                if let Some(pos) = bg.interact_pointer_pos().or_else(|| ctx.pointer_interact_pos()) {
                    self.marquee_start = Some(pos);
                    self.marquee_additive = ctx.input(|i| i.modifiers.command || i.modifiers.shift);
                }
            }
            if bg.clicked() && self.marquee_start.is_none() {
                let tab = &mut self.search_tabs[self.active_search_tab];
                tab.selected_paths.clear();
                tab.primary_selected = None;
                tab.selection_anchor = None;
            }
            self.attach_background_context_menu(bg);
        }

        if let Some(start) = self.marquee_start {
            let primary_down = ctx.input(|i| i.pointer.primary_down());
            if let Some(cur) = ctx.pointer_latest_pos() {
                let mrect = egui::Rect::from_two_pos(start, cur);
                let painter = ctx.layer_painter(egui::LayerId::new(
                    egui::Order::Foreground,
                    egui::Id::new("marquee_selection_box"),
                ));
                painter.rect_filled(
                    mrect,
                    0.0,
                    Color32::from_rgba_unmultiplied(
                        theme::ACCENT.r(),
                        theme::ACCENT.g(),
                        theme::ACCENT.b(),
                        38,
                    ),
                );
                painter.rect_stroke(mrect, 0.0, egui::Stroke::new(1.0_f32, theme::ACCENT));

                let tab = &mut self.search_tabs[self.active_search_tab];
                if !self.marquee_additive {
                    tab.selected_paths.clear();
                }
                let mut last_hit: Option<String> = None;
                for (path, r) in &self.frame_item_rects {
                    if mrect.intersects(*r) {
                        tab.selected_paths.insert(path.clone());
                        last_hit = Some(path.clone());
                    }
                }
                if let Some(hit) = last_hit {
                    tab.primary_selected = Some(hit);
                } else if !self.marquee_additive {
                    tab.primary_selected = None;
                }
            }
            if !primary_down {
                self.marquee_start = None;
            }
        }
    }

    fn selected_index(&self) -> Option<usize> {
        let tab = &self.search_tabs[self.active_search_tab];
        let prim = tab.primary_selected.as_deref()?;
        tab.results.iter().position(|r| r.path == prim)
    }

    fn apply_scroll_tracking(
        &mut self,
        out_offset: f32,
        viewport_h: f32,
        target_bounds: Option<(f32, f32)>,
    ) {
        let tab = &mut self.search_tabs[self.active_search_tab];
        tab.scroll_y = out_offset;
        if tab.scroll_to_selected {
            tab.scroll_to_selected = false;
            if let Some((top, bottom)) = target_bounds {
                if top < out_offset {
                    tab.restore_scroll_y = Some(top.max(0.0));
                } else if bottom > out_offset + viewport_h {
                    tab.restore_scroll_y = Some((bottom - viewport_h).max(0.0));
                }
            }
        }
    }

    fn paint_item_checkbox(
        &self,
        ui: &egui::Ui,
        rect: egui::Rect,
        is_selected: bool,
        hovered: bool,
    ) -> Option<egui::Rect> {
        if !self.config.show_item_checkboxes {
            return None;
        }
        if !is_selected && !hovered {
            return Some(rect);
        }
        let painter = ui.painter();
        painter.rect_filled(
            rect,
            0.0,
            if is_selected {
                theme::ACCENT
            } else {
                theme::BG_SURFACE
            },
        );
        painter.rect_stroke(
            rect,
            0.0,
            egui::Stroke::new(
                1.0_f32,
                if is_selected {
                    theme::ACCENT
                } else {
                    theme::BORDER_SUBTLE
                },
            ),
        );
        if is_selected {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "✓",
                egui::FontId::proportional(10.5),
                Color32::WHITE,
            );
        }
        Some(rect)
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_item_interactions(
        &mut self,
        ctx: &Context,
        ui: &egui::Ui,
        idx: usize,
        rec: &FileRecord,
        rect: egui::Rect,
        cb_rect: Option<egui::Rect>,
        resp: &egui::Response,
        actions: &mut Vec<ItemAction>,
    ) {
        self.frame_item_rects.push((rec.path.clone(), rect));

        if resp.clicked() {
            let clicked_cb = cb_rect.is_some_and(|r| {
                resp.interact_pointer_pos()
                    .is_some_and(|p| r.expand(2.0).contains(p))
            });
            if clicked_cb {
                actions.push(ItemAction::ToggleCheck {
                    idx,
                    rec: rec.clone(),
                });
            } else {
                let mods = ui.input(|i| i.modifiers);
                actions.push(ItemAction::Select {
                    idx,
                    rec: rec.clone(),
                    ctrl: mods.command,
                    shift: mods.shift,
                });
            }
        }
        if resp.double_clicked() {
            actions.push(ItemAction::Open(rec.clone()));
        }
        if resp.middle_clicked() && rec.is_dir {
            actions.push(ItemAction::OpenFolderInNewTab(rec.path.clone()));
        }
        if resp.drag_started() && self.dragging_paths.is_none() {
            let tab = &self.search_tabs[self.active_search_tab];
            let paths = if tab.selected_paths.contains(&rec.path) {
                tab.selected_paths.iter().cloned().collect()
            } else {
                vec![rec.path.clone()]
            };
            if !paths.is_empty() {
                self.dragging_paths = Some(paths);
            }
        }
        if rec.is_dir {
            let is_valid_drop = self.dragging_paths.as_ref().is_some_and(|srcs| {
                !srcs.iter().any(|s| s.eq_ignore_ascii_case(&rec.path))
            });
            if is_valid_drop && ctx.pointer_latest_pos().is_some_and(|p| rect.contains(p)) {
                ui.painter().rect_stroke(
                    rect,
                    0.0,
                    egui::Stroke::new(2.0_f32, theme::ACCENT),
                );
                self.drop_target_folder = Some(rec.path.clone());
            }
        }
    }

    fn ui_confirm_permanent_delete_modal(&mut self, ctx: &Context) {
        let Some(paths) = self.confirm_perm_delete.take() else {
            return;
        };
        let mut open = true;
        let mut confirm = false;
        let mut cancel = false;

        egui::Window::new("Delete Permanently")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(380.0)
            .show(ctx, |ui| {
                ui.colored_label(
                    theme::DANGER,
                    format!(
                        "Are you sure you want to permanently delete {} item(s)? This bypasses the Recycle Bin.",
                        paths.len()
                    ),
                );
                ui.add_space(6.0);
                for p in paths.iter().take(6) {
                    ui.label(RichText::new(p).small());
                }
                if paths.len() > 6 {
                    ui.label(RichText::new(format!("...and {} more", paths.len() - 6)).small());
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui
                        .button(RichText::new("Yes, Delete Permanently").color(theme::DANGER))
                        .clicked()
                    {
                        confirm = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });

        if cancel || !open {
            return;
        }
        if confirm {
            self.execute_permanent_delete(&paths);
        } else {
            self.confirm_perm_delete = Some(paths);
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
                    // The Scan button becomes Pause / Resume in the same spot; Stop sits beside it.
                    let paused = self.dup_pause.load(AtomicOrdering::Relaxed);
                    let stopping = self.dup_cancel.load(AtomicOrdering::Relaxed);
                    let label = if paused { "▶ Resume scan" } else { "⏸ Pause scan" };
                    if ui.add_enabled(!stopping, egui::Button::new(label)).clicked() {
                        self.dup_pause.store(!paused, AtomicOrdering::Relaxed);
                        self.status_line = if paused {
                            "Duplicate scan resumed.".to_string()
                        } else {
                            "Duplicate scan paused.".to_string()
                        };
                    }
                    if ui
                        .add_enabled(!stopping, egui::Button::new("⏹ Stop"))
                        .on_hover_text("Stop the scan and keep the matches confirmed so far")
                        .clicked()
                    {
                        self.dup_cancel.store(true, AtomicOrdering::Relaxed);
                        self.dup_pause.store(false, AtomicOrdering::Relaxed);
                        self.status_line = "Stopping duplicate scan...".to_string();
                    }
                } else if ui.button("🔍 Scan for Exact Duplicates").clicked() {
                    let _ = self.config.save();
                    self.dup_scanning = true;
                    self.dup_progress_text = "Starting duplicate scan...".to_string();
                    self.dup_progress_frac = 0.0;
                    // Fresh flags per run so a finished scan's Stop can never affect the next one.
                    self.dup_pause = Arc::new(AtomicBool::new(false));
                    self.dup_cancel = Arc::new(AtomicBool::new(false));
                    run_duplicate_scan_in_background(
                        self.config.db_path(),
                        self.config.duplicate_min_kb,
                        self.config.duplicate_excluded_folders.clone(),
                        self.dup_pause.clone(),
                        self.dup_cancel.clone(),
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
            if self.dup_scanning {
                // Big, plain-view progress while a scan runs.
                let paused = self.dup_pause.load(AtomicOrdering::Relaxed);
                let stopping = self.dup_cancel.load(AtomicOrdering::Relaxed);
                let text = if stopping {
                    "Stopping...".to_string()
                } else if paused {
                    format!("Paused  •  {}", self.dup_progress_text)
                } else {
                    self.dup_progress_text.clone()
                };
                ui.add_space(4.0);
                ui.add(
                    egui::ProgressBar::new(self.dup_progress_frac)
                        .text(RichText::new(text).strong().size(16.0))
                        .animate(!paused && !stopping),
                );
            }
            self.ui_duplicate_exclusions(ui);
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
                                let resp = ui.selectable_label(selected, label);
                                crate::ui_icons::copy_menu(&resp, &[("file name", first_name)]);
                                if resp.clicked() {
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

            if let Some(first) = group.files.first() {
                let preview_path = if first.category == "video" {
                    first.thumb_path.clone()
                } else if first.category == "image" {
                    Some(first.path.clone())
                } else {
                    None
                };
                if let Some(p) = preview_path {
                    if let Some(tex) = self.get_or_load_thumb(&p, 480) {
                        let sz = fit_aspect(tex.size_vec2(), Vec2::new(340.0, 190.0));
                        ui.image(egui::load::SizedTexture::new(tex.id(), sz));
                        ui.add_space(6.0);
                    }
                }
            }

            let mut trash_path: Option<String> = None;
            let mut show_in_hanap: Option<String> = None;
            let mut reveal_error: Option<String> = None;
            let mut exclude_folder: Option<String> = None;

            ui.push_id("dup_copies_scroll", |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for file in &group.files {
                            egui::Frame::none()
                                .fill(Color32::from_rgb(30, 33, 40))
                                .rounding(0.0)
                                .inner_margin(8.0)
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(&file.drive)
                                                .strong()
                                                .color(Color32::from_rgb(130, 215, 255)),
                                        );
                                        let name_resp = ui.label(RichText::new(&file.name).strong());
                                        dup_copy_menu(&name_resp, file, &mut exclude_folder);
                                        if file.duration_sec.is_some() {
                                            ui.label(format_duration(file.duration_sec));
                                        }
                                    });
                                    let path_resp = ui.label(
                                        RichText::new(&file.path)
                                            .small()
                                            .color(Color32::LIGHT_GRAY),
                                    );
                                    dup_copy_menu(&path_resp, file, &mut exclude_folder);
                                    ui.horizontal(|ui| {
                                        if ui.small_button("▶ Open").clicked() {
                                            if let Err(e) = open_file(&file.path) {
                                                reveal_error = Some(e);
                                            }
                                        }
                                        if ui
                                            .small_button("📁 Show in Hanap")
                                            .on_hover_text("Open a new Hanap window at this file's folder, with the file selected")
                                            .clicked()
                                        {
                                            show_in_hanap = Some(file.path.clone());
                                        }
                                        if ui
                                            .small_button("📂 Show in Explorer")
                                            .on_hover_text("Open this file's folder in Windows Explorer with the file selected")
                                            .clicked()
                                        {
                                            if let Err(e) = reveal_in_folder(&file.path) {
                                                reveal_error = Some(e);
                                            }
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

            if let Some(e) = reveal_error {
                self.status_line = e;
            }
            if let Some(p) = trash_path {
                self.trash_paths(&[p]);
            }
            if let Some(p) = show_in_hanap {
                self.open_in_new_hanap_window(&p);
            }
            if let Some(folder) = exclude_folder {
                self.exclude_from_duplicates(&folder);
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
                        .color(theme::SUCCESS),
                );
            });

            { let mut __r = ui.add(egui::TextEdit::multiline(&mut self.sql_input)
                    .code_editor()
                    .desired_rows(8)
                    .desired_width(f32::INFINITY),
            ); if crate::ui_icons::text_menu_multiline(&__r, &mut self.sql_input) { __r.mark_changed(); } __r };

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
                                .spacing([16.0, 4.0])
                                .show(ui, |ui| {
                                    for col in &res.columns {
                                        ui.label(RichText::new(col).strong());
                                    }
                                    ui.end_row();

                                    for row in &res.rows {
                                        for cell in row {
                                            let resp = ui.label(cell);
                                            if resp.secondary_clicked() || resp.context_menu_opened() {
                                                let line = row.join("\t");
                                                crate::ui_icons::copy_menu(&resp, &[("cell", cell), ("row", &line)]);
                                            }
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
                    ui.horizontal(|ui| {
                        self.ui_preview_speed_picker(ui);
                    });

                    ui.add_space(8.0);

                    let mut scan_now: Option<String> = None;
                    let mut remove_idx: Option<usize> = None;
                    let mut changed = false;

                    egui::Grid::new("drives_grid")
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
                                crate::ui_icons::copy_menu(&ui.label(RichText::new(&drv.root_path).strong()), &[("path", &drv.root_path)]);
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
                        { let mut __r = ui.add(egui::TextEdit::singleline(&mut self.new_drive_path)
                                .hint_text(r"e.g. D:\ or E:\Videos")
                                .desired_width(180.0),
                        ); if crate::ui_icons::text_menu(&__r, &mut self.new_drive_path) { __r.mark_changed(); } __r };
                        { let mut __r = ui.add(egui::TextEdit::singleline(&mut self.new_drive_label)
                                .hint_text("Label")
                                .desired_width(120.0),
                        ); if crate::ui_icons::text_menu(&__r, &mut self.new_drive_label) { __r.mark_changed(); } __r };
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
                    ui.heading("Appearance & Text Size");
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
                        .color(Color32::LIGHT_GRAY),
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

                    ui.add_space(14.0);
                    ui.heading("Animations");
                    {
                        let an = &mut self.config.anim;
                        let mut ch = false;
                        ch |= ui.checkbox(&mut an.enabled, "Animations on").on_hover_text("Master switch. Off = nothing animates and the app only redraws when something changes.").changed();
                        ui.add_enabled_ui(an.enabled, |ui| {
                            ui.horizontal(|ui| {
                                ui.label("Speed");
                                for (lab, v) in [("Slow", 0.5_f32), ("Normal", 1.0), ("Fast", 2.0)] {
                                    if ui.selectable_label((an.speed - v).abs() < 0.01, lab).clicked() {
                                        an.speed = v;
                                        ch = true;
                                    }
                                }
                            });
                            ch |= ui.checkbox(&mut an.hover_fade, "Hover fade").changed();
                            ch |= ui.checkbox(&mut an.hover_grow, "Icon grows on hover").changed();
                            ch |= ui.checkbox(&mut an.sheen, "Metal sheen on hover").changed();
                            ch |= ui.checkbox(&mut an.select_glow, "Selection glow").changed();
                            ch |= ui.checkbox(&mut an.ripple, "Click ripple").changed();
                            ch |= ui.checkbox(&mut an.cascade, "Scan-line reveal when a folder opens").changed();
                            ch |= ui.checkbox(&mut an.drive_bars, "Drive bars fill up").changed();
                        });
                        if ch {
                            let _ = self.config.save();
                        }
                    }

                    ui.add_space(14.0);
                    ui.heading("Default File Manager (Replace Windows Explorer for Folders)");
                    ui.label(
                        RichText::new(
                            "Routes Win+E / desktop / shell folder opens directly into Hanap via per-user HKCU registry keys (no admin needed, CLSID/shell: links auto-forward to explorer.exe). Restorable in 1 click.",
                        )
                        .small()
                        .color(Color32::LIGHT_GRAY),
                    );
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if self.default_fm_installed {
                            ui.colored_label(
                                theme::SUCCESS,
                                "✔ Hanap is set as your default folder handler",
                            );
                            if ui.button("Restore Windows Explorer Default").clicked() {
                                match restore_windows_explorer_default() {
                                    Ok(msg) => {
                                        self.default_fm_installed = false;
                                        self.status_line = msg;
                                    }
                                    Err(e) => self.status_line = e,
                                }
                            }
                        } else {
                            ui.label("Windows Explorer is currently the default.");
                            if ui.button("🚀 Make Hanap Default File Manager").clicked() {
                                match install_default_file_manager() {
                                    Ok(msg) => {
                                        self.default_fm_installed = true;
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
                            { let mut __r = ui.add(egui::TextEdit::singleline(&mut self.config.data_dir)
                                    .desired_width(360.0),
                            ); if crate::ui_icons::text_menu(&__r, &mut self.config.data_dir) { __r.mark_changed(); } __r };
                            ui.end_row();

                            ui.label("FFmpeg / FFprobe folder (optional):");
                            { let mut __r = ui.add(egui::TextEdit::singleline(&mut self.config.ffmpeg_dir)
                                    .hint_text(r"Leave blank for PATH, or e.g. E:\dev\Programs\ffmpeg\bin")
                                    .desired_width(360.0),
                            ); if crate::ui_icons::text_menu(&__r, &mut self.config.ffmpeg_dir) { __r.mark_changed(); } __r };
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
                    let save_clicked = ui.button("💾 Save Settings & Re-check Tools").clicked();
                    if save_clicked && self.config.data_dir.trim().is_empty() {
                        self.status_line = "Not saved: the Database & Thumbnail Cache folder can't be empty.".to_string();
                    } else if save_clicked {
                        let _ = self.config.ensure_data_dirs();
                        let _ = self.config.save();
                        self.ffmpeg_status = check_ffmpeg_available(&self.config.ffmpeg_dir);
                        if let Ok(d) = Database::open(&self.config.db_path()) {
                            let _ = d.sync_drive_configs(&self.config.drives);
                            self.db = Some(d);
                        }
                        self.refresh_stats();
                        self.mark_all_tabs_dirty();
                        self.refresh_active_tab();
                        self.status_line = "Settings saved.".to_string();
                    }
                });
            });
        });
    }
}

fn launch_live_disk_search(
    tab_id: usize,
    generation: u64,
    root_dir: String,
    query: SearchQuery,
    show_hidden: bool,
    ignored_names: Vec<String>,
    tx: Sender<BgEvent>,
) {
    std::thread::spawn(move || {
        let ignored_lower: HashSet<String> = ignored_names
            .iter()
            .map(|s| s.to_ascii_lowercase())
            .collect();
        let tokens = tokenize_search_text(&query.text);
        let now_ts = chrono::Utc::now().timestamp();
        let cat_filter = query.category.as_db_str();
        let mut results = Vec::new();

        let walker = WalkDir::new(&root_dir).into_iter().filter_entry(|entry| {
            if entry.depth() == 0 {
                return true;
            }
            if entry.file_type().is_dir() {
                if let Some(name) = entry.file_name().to_str() {
                    if ignored_lower.contains(&name.to_ascii_lowercase()) {
                        return false;
                    }
                }
            }
            if !show_hidden && is_hidden_or_system(entry.path()) {
                return false;
            }
            true
        });

        for entry_res in walker {
            let Ok(entry) = entry_res else {
                continue;
            };
            if entry.depth() == 0 {
                continue;
            }
            let path = entry.path();
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let is_dir = meta.is_dir();
            let size_bytes = if is_dir { 0 } else { meta.len() as i64 };
            let modified_ts = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            let created_ts = meta
                .created()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);

            let full_path = normalize_windows_path(&path.to_string_lossy());
            let name = entry.file_name().to_string_lossy().to_string();
            let parent_dir = path
                .parent()
                .map(|p| normalize_windows_path(&p.to_string_lossy()))
                .unwrap_or_default();
            let drive = extract_drive_label(path);
            let ext = if is_dir {
                String::new()
            } else {
                path.extension()
                    .map(|e| e.to_string_lossy().to_ascii_lowercase())
                    .unwrap_or_default()
            };
            let category = classify_extension(&ext, is_dir).to_string();

            if let Some(cf) = cat_filter {
                if category != cf {
                    continue;
                }
            }

            if !matches_live_tokens(
                &name,
                &parent_dir,
                &ext,
                &category,
                is_dir,
                size_bytes,
                modified_ts,
                &tokens,
                now_ts,
            ) {
                continue;
            }

            results.push(FileRecord {
                id: -((results.len() as i64) + 1),
                path: full_path,
                name,
                parent_dir,
                drive,
                ext,
                category,
                is_dir,
                size_bytes,
                modified_ts,
                created_ts,
                duration_sec: None,
                width: None,
                height: None,
                codec: None,
                fps: None,
                bitrate_kbps: None,
                thumb_path: None,
                probe_status: None,
            });

            if results.len() >= query.limit {
                break;
            }
        }

        let _ = tx.send(BgEvent::LiveSearchResults {
            tab_id,
            generation,
            records: results,
        });
    });
}

#[allow(clippy::too_many_arguments)]
fn matches_live_tokens(
    name: &str,
    parent_dir: &str,
    ext: &str,
    category: &str,
    is_dir: bool,
    size_bytes: i64,
    modified_ts: i64,
    tokens: &[String],
    now_ts: i64,
) -> bool {
    let name_l = name.to_ascii_lowercase();
    let parent_l = parent_dir.to_ascii_lowercase();

    for token in tokens {
        let lower = token.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("ext:").or_else(|| lower.strip_prefix("*.")) {
            let wanted = rest.trim_start_matches('.');
            if !wanted.is_empty() && !ext.eq_ignore_ascii_case(wanted) {
                return false;
            }
            continue;
        }
        if let Some(rest) = lower.strip_prefix("kind:") {
            if let Some(cat) = map_kind_filter(rest) {
                if category != cat {
                    return false;
                }
                continue;
            }
        }
        if let Some(rest) = lower.strip_prefix("size:") {
            if let Some((op, low, high)) = parse_size_condition(rest) {
                if is_dir {
                    return false;
                }
                let ok = match (op, high) {
                    ("range", Some(hi)) => size_bytes >= low && size_bytes <= hi,
                    (">=", _) => size_bytes >= low,
                    ("<=", _) => size_bytes <= low,
                    (">", _) => size_bytes > low,
                    ("<", _) => size_bytes < low,
                    ("=", _) => size_bytes == low,
                    _ => true,
                };
                if !ok {
                    return false;
                }
                continue;
            }
        }
        if let Some(rest) = lower.strip_prefix("date:") {
            if let Some((start_ts, end_opt)) = parse_date_range(rest, now_ts) {
                if modified_ts < start_ts {
                    return false;
                }
                if let Some(end_ts) = end_opt {
                    if modified_ts >= end_ts {
                        return false;
                    }
                }
                continue;
            }
        }
        if let Some(neg) = lower.strip_prefix('-') {
            if !neg.is_empty() && (name_l.contains(neg) || parent_l.contains(neg)) {
                return false;
            }
            continue;
        }
        if !name_l.contains(&lower) && !parent_l.contains(&lower) {
            return false;
        }
    }
    true
}

fn sort_records(records: &mut [FileRecord], field: ColumnId, order: SortOrder) {
    records.sort_by(|a, b| {
        // Folders always come first in Windows Explorer
        match b.is_dir.cmp(&a.is_dir) {
            Ordering::Equal => {}
            other => return other,
        }

        let cmp = match field {
            ColumnId::Name => natural_cmp(&a.name, &b.name),
            ColumnId::Drive => a
                .drive
                .cmp(&b.drive)
                .then_with(|| natural_cmp(&a.name, &b.name)),
            ColumnId::Category => friendly_type_label(a)
                .cmp(&friendly_type_label(b))
                .then_with(|| natural_cmp(&a.name, &b.name)),
            ColumnId::Extension => a
                .ext
                .cmp(&b.ext)
                .then_with(|| natural_cmp(&a.name, &b.name)),
            ColumnId::Size => a
                .size_bytes
                .cmp(&b.size_bytes)
                .then_with(|| natural_cmp(&a.name, &b.name)),
            ColumnId::Duration => compare_opt_f64(a.duration_sec, b.duration_sec, order)
                .then_with(|| natural_cmp(&a.name, &b.name)),
            ColumnId::Resolution => compare_opt_i64(
                a.width.zip(a.height).map(|(w, h)| w * h),
                b.width.zip(b.height).map(|(w, h)| w * h),
                order,
            ),
            ColumnId::FrameWidth => compare_opt_i64(a.width, b.width, order),
            ColumnId::FrameHeight => compare_opt_i64(a.height, b.height, order),
            ColumnId::Codec => match (&a.codec, &b.codec) {
                (Some(x), Some(y)) => x.to_ascii_lowercase().cmp(&y.to_ascii_lowercase()),
                (Some(_), None) => return Ordering::Less,
                (None, Some(_)) => return Ordering::Greater,
                (None, None) => Ordering::Equal,
            },
            ColumnId::Fps => compare_opt_f64(a.fps, b.fps, order),
            ColumnId::Bitrate => compare_opt_i64(a.bitrate_kbps, b.bitrate_kbps, order),
            ColumnId::Modified => a
                .modified_ts
                .cmp(&b.modified_ts)
                .then_with(|| natural_cmp(&a.name, &b.name)),
            ColumnId::Created => a
                .created_ts
                .cmp(&b.created_ts)
                .then_with(|| natural_cmp(&a.name, &b.name)),
            ColumnId::FolderPath => natural_cmp(&a.parent_dir, &b.parent_dir)
                .then_with(|| natural_cmp(&a.name, &b.name)),
            ColumnId::FullPath => natural_cmp(&a.path, &b.path),
        };

        match order {
            SortOrder::Asc => cmp,
            SortOrder::Desc => cmp.reverse(),
        }
    });
}

fn compare_opt_f64(a: Option<f64>, b: Option<f64>, order: SortOrder) -> Ordering {
    match (a, b) {
        (Some(x), Some(y)) => x.partial_cmp(&y).unwrap_or(Ordering::Equal),
        (Some(_), None) => match order {
            SortOrder::Asc => Ordering::Less,
            SortOrder::Desc => Ordering::Greater,
        },
        (None, Some(_)) => match order {
            SortOrder::Asc => Ordering::Greater,
            SortOrder::Desc => Ordering::Less,
        },
        (None, None) => Ordering::Equal,
    }
}

fn compare_opt_i64(a: Option<i64>, b: Option<i64>, order: SortOrder) -> Ordering {
    match (a, b) {
        (Some(x), Some(y)) => x.cmp(&y),
        (Some(_), None) => match order {
            SortOrder::Asc => Ordering::Less,
            SortOrder::Desc => Ordering::Greater,
        },
        (None, Some(_)) => match order {
            SortOrder::Asc => Ordering::Greater,
            SortOrder::Desc => Ordering::Less,
        },
        (None, None) => Ordering::Equal,
    }
}

fn display_name_for(rec: &FileRecord, show_ext: bool) -> String {
    if rec.is_dir || show_ext || rec.ext.is_empty() {
        rec.name.clone()
    } else {
        Path::new(&rec.name)
            .file_stem()
            .and_then(|s| s.to_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| rec.name.clone())
    }
}

fn column_resizer(
    ui: &mut egui::Ui,
    width: &mut f32,
    min_w: f32,
    max_w: f32,
    height: f32,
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
            egui::pos2(rect.center().x, rect.top() + 4.0),
            egui::pos2(rect.center().x, rect.bottom() - 4.0),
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
        + 28.0;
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
            + 20.0;
        if w > max_w {
            max_w = w;
        }
    }
    max_w.clamp(col_id.min_width(), col_id.max_width())
}

fn paint_aligned_cell_dimmed(
    ui: &mut egui::Ui,
    size: Vec2,
    text: impl Into<egui::WidgetText>,
    base_fill: Option<Color32>,
    hover_fill: Option<Color32>,
    dimmed: bool,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
    if ui.is_rect_visible(rect) {
        if let Some(fill) = base_fill {
            ui.painter().rect_filled(rect, 0.0, fill);
        } else if resp.hovered() {
            if let Some(fill) = hover_fill {
                ui.painter().rect_filled(rect, 0.0, fill);
            }
        }
        let text_rect = egui::Rect::from_min_max(
            egui::pos2(rect.left() + 6.0, rect.top()),
            egui::pos2((rect.right() - 4.0).max(rect.left() + 6.0), rect.bottom()),
        );
        let widget_text: egui::WidgetText = text.into();
        let galley = widget_text.into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            text_rect.width().max(1.0),
            egui::TextStyle::Body,
        );
        let pos = egui::pos2(text_rect.left(), rect.center().y - galley.size().y * 0.5);
        let color = if dimmed {
            Color32::from_gray(145)
        } else {
            ui.visuals().text_color()
        };
        ui.painter()
            .with_clip_rect(text_rect.intersect(ui.clip_rect()))
            .galley(pos, galley, color);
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
    paint_aligned_cell_dimmed(
        ui,
        Vec2::new(width, height),
        theme::semibold(title, font_size).color(color),
        None,
        Some(theme::BG_ELEVATED),
        false,
    )
}

fn format_column_cell(rec: &FileRecord, id: ColumnId, max_chars: usize) -> String {
    match id {
        ColumnId::Name => truncate_str(&rec.name, max_chars),
        ColumnId::Drive => rec.drive.clone(),
        ColumnId::Category => friendly_type_label(rec),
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
    selected_snapshot: &[String],
    pinned_snapshot: &[String],
    actions: &mut Vec<ItemAction>,
) {
    let target_paths: Vec<String> = if selected_snapshot.contains(&rec.path) && selected_snapshot.len() > 1
    {
        selected_snapshot.to_vec()
    } else {
        vec![rec.path.clone()]
    };
    let is_pinned = rec.is_dir
        && pinned_snapshot
            .iter()
            .any(|p| p.eq_ignore_ascii_case(&rec.path));

    resp.context_menu(|ui| {
        if ui.button("▶ Open").clicked() {
            actions.push(ItemAction::Open(rec.clone()));
            ui.close_menu();
        }
        if !rec.is_dir && ui.button("🔧 Open with…").clicked() {
            actions.push(ItemAction::OpenWith(rec.path.clone()));
            ui.close_menu();
        }
        if !rec.is_dir
            && rec.ext.eq_ignore_ascii_case("zip")
            && ui.button("📦 Extract All…").clicked()
        {
            actions.push(ItemAction::ExtractZip(rec.path.clone()));
            ui.close_menu();
        }
        if rec.is_dir {
            if ui.button("➕ Open in New Tab").clicked() {
                actions.push(ItemAction::OpenFolderInNewTab(rec.path.clone()));
                ui.close_menu();
            }
            if is_pinned {
                if ui.button("📌 Unpin from Quick Access").clicked() {
                    actions.push(ItemAction::UnpinFolder(rec.path.clone()));
                    ui.close_menu();
                }
            } else if ui.button("📌 Pin to Quick Access").clicked() {
                actions.push(ItemAction::PinFolder(rec.path.clone()));
                ui.close_menu();
            }
            if ui.button("♊ Exclude from Duplicates").clicked() {
                actions.push(ItemAction::ExcludeFromDuplicates(rec.path.clone()));
                ui.close_menu();
            }
        } else {
            if ui.button("🔍 Open Parent Folder").clicked() {
                actions.push(ItemAction::OpenFolderInCurrentTab(rec.parent_dir.clone()));
                ui.close_menu();
            }
            if ui.button("➕ Open Parent in New Tab").clicked() {
                actions.push(ItemAction::OpenFolderInNewTab(rec.parent_dir.clone()));
                ui.close_menu();
            }
        }

        ui.separator();
        if ui.button("✂ Cut (Ctrl+X)").clicked() {
            actions.push(ItemAction::CutFiles(target_paths.clone()));
            ui.close_menu();
        }
        if ui.button("📋 Copy (Ctrl+C)").clicked() {
            actions.push(ItemAction::CopyFiles(target_paths.clone()));
            ui.close_menu();
        }
        if ui.button("🗜 Compress to ZIP").clicked() {
            actions.push(ItemAction::CompressZip(target_paths.clone()));
            ui.close_menu();
        }
        if ui.button("🔗 Create Shortcut").clicked() {
            actions.push(ItemAction::CreateShortcut(rec.path.clone()));
            ui.close_menu();
        }
        if ui.button("✏ Rename (F2)").clicked() {
            actions.push(ItemAction::BeginRename(rec.clone()));
            ui.close_menu();
        }
        if ui
            .button(RichText::new("🗑 Move to Recycle Bin (Del)").color(theme::DANGER))
            .clicked()
        {
            actions.push(ItemAction::Trash(target_paths.clone()));
            ui.close_menu();
        }
        if ui
            .button(RichText::new("⚠ Delete Permanently (Shift+Del)").color(theme::DANGER))
            .clicked()
        {
            actions.push(ItemAction::RequestPermanentDelete(target_paths.clone()));
            ui.close_menu();
        }

        ui.separator();
        if ui.button("📂 Open File Location (Explorer)").clicked() {
            actions.push(ItemAction::RevealInExplorer(rec.path.clone()));
            ui.close_menu();
        }
        if ui.button("📋 Copy as Path").clicked() {
            let quoted = target_paths
                .iter()
                .map(|p| format!("\"{}\"", p))
                .collect::<Vec<_>>()
                .join("\n");
            actions.push(ItemAction::CopyText(quoted, "path"));
            ui.close_menu();
        }
        if ui.button("📋 Copy Full Path").clicked() {
            actions.push(ItemAction::CopyText(rec.path.clone(), "full path"));
            ui.close_menu();
        }
        if ui.button("📋 Copy File Name").clicked() {
            actions.push(ItemAction::CopyText(rec.name.clone(), "file name"));
            ui.close_menu();
        }
        if rec.category == "video" && rec.id > 0 && ui.button("🔄 Refresh Preview Frame").clicked()
        {
            actions.push(ItemAction::RefreshVideoFrame(rec.clone()));
            ui.close_menu();
        }
        ui.separator();
        if ui.button("ℹ Properties (Alt+Enter)").clicked() {
            actions.push(ItemAction::OpenProperties(rec.path.clone()));
            ui.close_menu();
        }
        if cfg!(windows) && ui.button("⋯ More Windows options").clicked() {
            let mut paths = vec![rec.path.clone()];
            paths.extend(target_paths.iter().filter(|p| **p != rec.path).cloned());
            actions.push(ItemAction::WindowsMenu(paths));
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

/// Right-click on a duplicate's name or path.
fn dup_copy_menu(resp: &egui::Response, file: &FileRecord, exclude: &mut Option<String>) {
    resp.context_menu(|ui| {
        for (what, text) in [
            ("path", &file.path),
            ("folder path", &file.parent_dir),
            ("file name", &file.name),
        ] {
            if ui.button(format!("Copy {}", what)).clicked() {
                crate::ui_icons::copy_and_note(ui.ctx(), what, text.clone());
                ui.close_menu();
            }
        }
        ui.separator();
        if ui.button("Exclude this folder from Duplicates").clicked() {
            *exclude = Some(file.parent_dir.clone());
            ui.close_menu();
        }
    });
}

fn size_refresh_tip(wanted: &[Wanted]) -> &'static str {
    if wanted.iter().any(|w| w.archive) {
        "Check archive folder for changes (reads the drive)"
    } else {
        "Recount folder size"
    }
}

fn counts_text(t: Totals) -> String {
    format!("{} file(s), {} folder(s)", t.files, t.folders)
}

fn size_note(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).small().color(theme::TEXT_MUTED));
}

/// Size, Contains and Checked rows inside the Preview's details grid.
fn ui_folder_size_rows(ui: &mut egui::Ui, sizes: &FolderSizes, folder: &Wanted) {
    let report = sizes.report(folder);
    let totals = report.and_then(|r| r.totals()).or_else(|| sizes.partial(folder));
    let size = match report {
        Some(Report::Live(t)) => format_bytes(t.bytes as i64),
        Some(Report::Saved { totals, .. }) => format!("{} (saved)", format_bytes(totals.bytes as i64)),
        Some(Report::NothingSaved) => "Nothing saved".to_string(),
        Some(Report::Ignored) => "Not counted".to_string(),
        Some(Report::Link) => "Link".to_string(),
        Some(Report::Failed(_)) => "Unavailable".to_string(),
        None => match sizes.partial(folder) {
            Some(t) => format!("Calculating… {}", format_bytes(t.bytes as i64)),
            None => "Calculating…".to_string(),
        },
    };
    ui.label(RichText::new("Size:").strong());
    ui.label(size);
    ui.end_row();

    if let Some(t) = totals {
        ui.label(RichText::new("Contains:").strong());
        ui.label(counts_text(t));
        ui.end_row();
    }
    if folder.archive {
        let checked = match report {
            _ if sizes.is_refreshing() => "Checking…".to_string(),
            Some(Report::Saved { checked_ts, .. }) => format_timestamp(*checked_ts),
            _ => "—".to_string(),
        };
        ui.label(RichText::new("Checked:").strong());
        ui.label(checked);
        ui.end_row();
    }
}

/// Plain-words explanation under the grid when the size needs one.
fn ui_folder_size_notes(ui: &mut egui::Ui, sizes: &FolderSizes, folder: &Wanted) {
    match sizes.report(folder) {
        Some(Report::Saved { .. }) => size_note(
            ui,
            "Archive drive: size from the saved list. Ignored folders are left out.",
        ),
        Some(Report::NothingSaved) => size_note(
            ui,
            "The saved list has nothing inside this folder. Refresh to check the drive.",
        ),
        Some(Report::Ignored) => size_note(ui, "This folder is on the ignored list, so scans leave it out."),
        Some(Report::Link) => size_note(ui, "Links and junctions are not followed."),
        Some(Report::Failed(e)) => size_note(ui, e),
        Some(Report::Live(t)) if t.skipped > 0 => size_note(
            ui,
            &format!("Incomplete: {} item(s) could not be read.", t.skipped),
        ),
        _ => {}
    }
}

/// "Total size" for a multi-selection: selected files plus everything inside selected folders.
fn ui_total_size(ui: &mut egui::Ui, sizes: &FolderSizes, folders: &[Wanted], file_bytes: i64) {
    let mut bytes = file_bytes.max(0) as u64;
    let (mut pending, mut missing, mut skipped, mut saved) = (0, 0, 0, 0);
    let mut oldest: Option<i64> = None;
    for folder in folders {
        match sizes.report(folder) {
            Some(Report::Live(t)) => {
                bytes += t.bytes;
                skipped += t.skipped;
            }
            Some(Report::Saved { totals, checked_ts }) => {
                bytes += totals.bytes;
                saved += 1;
                oldest = Some(oldest.map_or(*checked_ts, |o| o.min(*checked_ts)));
            }
            Some(Report::Link) => {}
            Some(_) => missing += 1,
            None => {
                pending += 1;
                bytes += sizes.partial(folder).map(|t| t.bytes).unwrap_or(0);
            }
        }
    }
    let total = format_bytes(bytes as i64);
    if pending > 0 {
        ui.label(format!("Total size: calculating… {}", total));
    } else {
        ui.label(format!("Total size: {}", total));
    }
    if saved > 0 {
        size_note(
            ui,
            &format!(
                "{} archive folder(s) from the saved list, oldest check {}. Ignored folders are left out.",
                saved,
                format_timestamp(oldest.unwrap_or(0))
            ),
        );
    }
    if sizes.is_refreshing() {
        size_note(ui, "Checking archive folders…");
    }
    if missing > 0 {
        size_note(ui, &format!("Incomplete: {} folder(s) have no size.", missing));
    }
    if skipped > 0 {
        size_note(ui, &format!("Incomplete: {} item(s) could not be read.", skipped));
    }
}
