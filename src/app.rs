use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering as AtomicOrdering};
use std::sync::Arc;
use std::time::{Duration, Instant, UNIX_EPOCH};

use crossbeam_channel::{Receiver, Sender};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use egui::{Color32, Context, RichText, TextureHandle, Vec2};
use walkdir::WalkDir;

use crate::config::{AppConfig, PreviewScanSpeed};
use crate::foldersize::{is_archive_path, FolderSizes, Report, Totals, Wanted};
use crate::db::{
    map_kind_filter, parse_date_range, parse_size_condition, tokenize_search_text, Database,
};
use crate::drive_release::HeldWatcher;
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
use crate::window_memory::{LastSession, SavedWindow, WindowMemory};
use crate::window_place::WindowPlace;
use crate::util::{
    classify_extension, extract_drive_label, format_bytes, format_duration, format_resolution,
    format_timestamp, group_label_for, install_default_file_manager, install_windows_context_menu,
    is_default_file_manager_installed, is_windows_context_menu_installed, move_to_recycle_bin,
    open_file, open_in_explorer, open_recycle_bin, remove_windows_context_menu, restore_windows_explorer_default,
    reveal_in_folder,
};
use crate::video::{
    check_ffmpeg_available, probe_pending_videos_in_background, probe_single_video_in_background,
};
use crate::win_fs::{
    autocomplete_folder_paths, create_new_folder,
    detect_transfer_conflicts,
    friendly_type_label, get_clipboard_files, get_known_folders,
    is_hidden_or_system, is_text_previewable, list_subdirectories, list_system_drives, natural_cmp,
    normalize_windows_path, open_properties_dialog, open_with_dialog,
    parent_of_path, path_breadcrumbs, permanent_delete, read_directory_entries, read_text_preview,
    rename_entry, run_file_transfer_in_background, set_clipboard_files, watch_single_folder,
    clear_clipboard, clipboard_has_files, clipboard_prefers_move, clipboard_sequence,
    DriveInfo, KnownFolder,
};

// [Claude] 1.0.7: parts of app.rs moved into src/app/, unchanged.
mod navigation;
mod events;
mod file_ops;
mod shortcuts;
mod nav_pane;
mod top_chrome;
mod this_pc;
mod details_view;
mod item_views;
mod preview_pane;
mod interaction;
mod duplicates_tab;
mod sql_tab;
mod settings_tab;
mod live_search;
mod columns;
mod right_click;
mod drive_menu;
mod folder_views;
mod gathered;
mod folder_covers;
mod shared_settings;
mod appearance_settings;
mod opens_with;
mod overlays;
#[cfg(test)]
mod bench;
#[cfg(test)]
mod hit_probe;
#[cfg(test)]
mod drive_probe;
#[cfg(test)]
mod appearance_probe;
#[cfg(test)]
mod rename_probe;
mod loader;
mod perf;
use live_search::*;
use loader::*;
use columns::*;
use right_click::*;
use folder_views::has_own_view;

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

impl UndoOp {
    fn name(&self) -> &'static str {
        match self {
            UndoOp::Rename { .. } => "Rename",
            UndoOp::Move { .. } => "Move",
            UndoOp::NewFolder { .. } => "New Folder",
        }
    }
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
    /// [Claude] 1.0.14: set while the loader reads this tab (since when, for the "Loading" note).
    loading: Option<Instant>,
    /// The place the shown results belong to (None while a new place is being read).
    loaded_location: Option<TabLocation>,
    /// Subfolders kept out of the list, behind the Folders row (gathered.rs).
    folders: Vec<FileRecord>,
    /// "Folders in one entry" as this tab last used it.
    gather_folders: bool,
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
            loading: None,
            loaded_location: None,
            folders: Vec::new(),
            gather_folders: false,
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

    fn tab_icon(&self) -> crate::ui_icons::Icon {
        if !self.query.text.trim().is_empty() {
            return crate::ui_icons::Icon::Search;
        }
        match &self.location {
            TabLocation::ThisPc => crate::ui_icons::Icon::ThisPc,
            TabLocation::AllIndexed => crate::ui_icons::Icon::Star,
            TabLocation::Folder(folder) => {
                let trimmed = folder.trim().trim_end_matches(['\\', '/']);
                if trimmed.len() == 2 && trimmed.ends_with(':') {
                    crate::ui_icons::Icon::Drive
                } else {
                    crate::ui_icons::Icon::Folder
                }
            }
        }
    }

    fn title(&self) -> String {
        if !self.query.text.trim().is_empty() {
            return format!("\"{}\"", truncate_str(self.query.text.trim(), 16));
        }
        match &self.location {
            TabLocation::ThisPc => "This PC".to_string(),
            TabLocation::AllIndexed => "All Indexed".to_string(),
            TabLocation::Folder(folder) => {
                let trimmed = folder.trim().trim_end_matches(['\\', '/']);
                if trimmed.len() == 2 && trimmed.ends_with(':') {
                    format!("{}\\", trimmed)
                } else if let Some(last) = Path::new(trimmed).file_name().and_then(|s| s.to_str())
                {
                    truncate_str(last, 18)
                } else {
                    truncate_str(folder, 18)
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
    /// Go to the folder of a search result, in this tab.
    OpenFileLocation(String),
    BeginRename(FileRecord),
    PinFolder(String),
    UnpinFolder(String),
    RefreshVideoFrame(FileRecord),
    Trash(Vec<String>),
    RequestPermanentDelete(Vec<String>),
    OpenProperties(String),
    ExcludeFromDuplicates(String),
    /// Give a folder its own view, or make it use the universal view again.
    ToggleOwnView(String),
    /// Show this picture or video on its folder's front.
    SetFolderCover { folder: String, picture: String },
    /// Let the folder pick its cover by itself again.
    ClearFolderCover(String),
    /// Right-click on an item.
    ShowMenu(FileRecord),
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
    /// Folder covers: which picture each folder shows (folder_covers.rs).
    covers: folder_covers::Covers,
    pending_thumbs: HashSet<String>,
    textures: HashMap<String, TextureHandle>,
    failed_textures: HashSet<String>,
    probing_ids: HashSet<i64>,

    // Native Windows drives, Quick Access & Navigation tree
    system_drives: Vec<DriveInfo>,
    known_folders: Vec<KnownFolder>,
    /// The Folders layer is open for this tab and place.
    folders_layer: Option<(usize, TabLocation)>,
    /// Set while a view draws that layer instead of the file list (gathered.rs).
    layer_pass: Option<gathered::LayerPass>,
    /// How high the folders in the layer are; None until they were drawn once.
    layer_height: Option<f32>,
    selected_drive_root: Option<String>,
    tree_expanded: HashSet<String>,
    tree_children_cache: HashMap<String, Vec<(String, String)>>,
    /// Tree folders whose subfolders the loader is listing.
    tree_loading: HashSet<String>,
    /// [Claude] 1.0.14: background reading (loader.rs).
    loader: Loader,
    /// Index totals were asked for less than a few seconds ago (the live watcher can fire constantly).
    last_stats_request: Instant,
    stats_wanted: bool,
    /// The index changed while a search is shown: re-run it, at most every few seconds.
    index_refresh_wanted: bool,
    last_index_refresh: Instant,
    /// Clipboard counter when clip_has_files was last read (Paste button state).
    clip_seq: Option<u32>,
    clip_has_files: bool,
    /// Slow-frame log (perf.rs).
    frame_clock: perf::FrameClock,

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
    /// Files dragged out of the window and dropped back onto it (ignored when Windows delivers
    /// them as an outside drop).
    drag_out_returned: Option<(Vec<String>, Instant)>,
    /// Which folder view is on screen (universal or a folder's own).
    view_keeper: crate::folder_view::ViewKeeper,
    dragging_col: Option<usize>,
    address_suggestions: Vec<String>,
    address_suggestions_for: String,
    transfer_conflict: Option<PendingTransferConflict>,
    active_transfer: Option<FileTransferProgress>,
    transfer_cancel: Arc<AtomicBool>,
    confirm_perm_delete: Option<Vec<String>>,
    /// Chosen in a drive's right-click menu this frame.
    drive_cmds: std::cell::RefCell<Vec<drive_menu::DriveCmd>>,
    drive_rename: Option<drive_menu::DriveRename>,
    /// Drives Hanap is ejecting now.
    ejecting: Vec<String>,
    /// An Eject that ended with the drive still in use, and the programs using it.
    eject_busy: Option<(String, Vec<String>)>,
    /// Just ejected, so its leaving is not news.
    ejected: Option<(String, Instant)>,
    /// Read the drive list once more at this time.
    drives_recheck: Option<Instant>,
    text_preview_cache: Option<(String, String, bool)>,
    folder_sizes: FolderSizes,
    select_address_once: bool,
    dup_exclude_input: String,
    #[cfg(windows)]
    shell_menu: crate::shell_menu::ShellMenu,
    /// The right-click menu on screen: what its Hanap lines do and what it is for.
    open_menu: Option<OpenMenu>,
    /// Where the items were in the last frame (Shift+F10 opens the menu there).
    last_item_rects: Vec<(String, egui::Rect)>,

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
    _watcher: Option<HeldWatcher>,
    active_folder_watcher: Option<(String, HeldWatcher)>,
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

    // Floating overlays: Quick Look (Space) & Command Palette (Ctrl+K)
    show_quick_look: bool,
    show_command_palette: bool,
    command_palette_query: String,
    command_palette_focus: bool,
    command_palette_selected: usize,

    /// Folder memory: the tabs (as keys) and front tab last written to this window's file.
    saved_tabs_key: (Vec<String>, usize),
    /// [Claude] 1.0.17: this window's entry in hanap_windows\ (None in headless tests).
    window_memory: Option<WindowMemory>,
    /// When the config file was last checked for other windows' changes.
    last_config_check: Instant,
    /// Font size and hidden-files setting last applied (to notice changes from other windows).
    shared_seen: (f32, bool, theme::Appearance),
    /// [Claude] 1.0.20: when Windows' colours were last read (Follow Windows).
    last_windows_colors_check: Instant,
    /// Remembers the window's size and place. None in headless tests.
    window_place: Option<WindowPlace>,
    last_place_check: Instant,
    /// Appearance changed by a drag that is not saved yet (saved when the pointer is let go).
    appearance_unsaved: bool,
    /// Filter typed in the font drop-down.
    font_filter: String,
    /// [Claude] 1.0.21: font names drawn in their own font (font_preview.rs).
    font_previews: crate::font_preview::FontPreviewWorker,
    font_preview_tex: HashMap<String, (Option<TextureHandle>, bool)>,
    /// [Claude] 1.0.20: programs that open each file type (opens_with.rs).
    open_with: crate::open_with::OpenWithWorker,
    openers: HashMap<String, Vec<opens_with::Opener>>,
}

impl HanapApp {
    /// `restore`: tabs (keys) and front tab handed over by the window that reopened the last
    /// session (hanap.exe --tabs).
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        initial_folder: Option<String>,
        select_file: Option<String>,
        restore: Option<(Vec<String>, usize)>,
    ) -> Self {
        let config = AppConfig::load();
        let (memory, last) = WindowMemory::start(&crate::window_memory::dir_next_to(&AppConfig::config_file_path()));
        let opened_with_folder = initial_folder.as_deref().is_some_and(|f| !f.trim().is_empty());
        let mut others: Vec<SavedWindow> = Vec::new();
        let others_open = last == LastSession::OthersRunning || restore.is_some();
        let reopen = match restore {
            Some(r) => Some(r),
            None if opened_with_folder || !config.reopen_last_tabs => None,
            None => match last {
                LastSession::Windows(mut list) if !list.is_empty() => {
                    let first = list.remove(0);
                    others = list;
                    Some((first.tabs, first.active))
                }
                // First start with 1.0.17: the tabs the old version saved.
                LastSession::NothingSaved => Some((config.last_tabs.clone(), config.last_active_tab)),
                _ => None,
            },
        };
        let mut app = Self::with_config(&cc.egui_ctx, config, initial_folder, select_file, reopen);
        app.window_memory = Some(memory);
        if let Ok(RawWindowHandle::Win32(handle)) = cc.window_handle().map(|h| h.as_raw()) {
            let dir = crate::window_memory::dir_next_to(&AppConfig::config_file_path());
            let (place, maximized) = WindowPlace::start(handle.hwnd.get(), &dir, others_open);
            app.window_place = Some(place);
            if maximized {
                cc.egui_ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
            }
        }
        if let Err(e) = app.shell_menu.start() {
            app.status_line = e;
        }
        let keys: Vec<String> = app.search_tabs.iter().map(|t| Self::tab_key(&t.location)).collect();
        let active = app.active_search_tab;
        if let Some(m) = app.window_memory.as_mut() {
            m.save(keys, active);
        }
        if !others.is_empty() {
            app.reopen_other_windows(others);
        }
        app
    }

    /// Starts one Hanap window per saved window (the last session's other windows).
    fn reopen_other_windows(&mut self, windows: Vec<SavedWindow>) {
        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        let mut opened = 0;
        for w in windows {
            let started = std::process::Command::new(&exe)
                .arg("--tabs")
                .arg(w.active.to_string())
                .args(&w.tabs)
                .spawn();
            if started.is_ok() {
                opened += 1;
            }
        }
        self.status_line = format!(
            "Reopened {} windows from last time.",
            opened + 1
        );
    }

    /// Builds the app on any egui context with a given config: the window, or the headless
    /// folder-to-folder test (bench.rs).
    fn with_config(
        egui_ctx: &Context,
        config: AppConfig,
        initial_folder: Option<String>,
        select_file: Option<String>,
        reopen: Option<(Vec<String>, usize)>,
    ) -> Self {
        let tree_expanded: HashSet<String> = config.tree_expanded.iter().cloned().collect();
        theme::apply_appearance(egui_ctx, &config.appearance, config.ui_font_size);
        let _ = config.ensure_data_dirs();

        let thumb_loader = ThumbLoader::new(Some(config.thumbs_dir()));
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
        #[cfg(windows)]
        {
            let (tx, ctx) = (bg_tx.clone(), egui_ctx.clone());
            crate::win_fs::watch_known_folders(move || {
                let open = tx.send(BgEvent::DrivesChanged).is_ok();
                ctx.request_repaint();
                open
            });
        }

        let initial_location = match initial_folder {
            Some(ref f) if !f.trim().is_empty() => TabLocation::Folder(normalize_windows_path(f)),
            _ => TabLocation::ThisPc,
        };

        let status_line = match &initial_location {
            TabLocation::Folder(f) => format!("Opened folder: {}", f),
            _ => "Ready — browse This PC or search across your indexed drives.".to_string(),
        };

        // Folder memory: the tabs new() chose to reopen (window_memory.rs).
        let reopened = reopen.and_then(|(keys, front)| Self::tabs_from_keys(&keys, front));
        let (search_tabs, active_search_tab, status_line) = match reopened {
            Some((locs, active)) => {
                let n = locs.len();
                let tabs: Vec<ExplorerTabState> = locs
                    .into_iter()
                    .enumerate()
                    .map(|(i, loc)| ExplorerTabState::new(i + 1, loc))
                    .collect();
                let msg = if n == 1 {
                    "Reopened the folder that was open last time.".to_string()
                } else {
                    format!("Reopened the {} tabs that were open last time.", n)
                };
                (tabs, active, msg)
            }
            None => (vec![ExplorerTabState::new(1, initial_location)], 0, status_line),
        };
        let next_tab_id = search_tabs.len() + 1;

        let mut app = Self {
            config,
            db,
            active_tab: ActiveTab::Explorer,
            search_tabs,
            active_search_tab,
            next_tab_id,
            saved_tabs_key: (Vec::new(), 0),
            window_memory: None,
            window_place: None,
            last_place_check: Instant::now(),
            last_config_check: Instant::now(),
            shared_seen: (0.0, false, theme::Appearance::default()),
            last_windows_colors_check: Instant::now(),
            appearance_unsaved: false,
            font_filter: String::new(),
            font_previews: crate::font_preview::FontPreviewWorker::new(),
            font_preview_tex: HashMap::new(),
            open_with: crate::open_with::OpenWithWorker::new(),
            openers: HashMap::new(),
            focus_search_once: false,
            focus_address_once: false,
            last_grid_cols: 4,
            thumb_loader,
            covers: folder_covers::Covers::new(egui_ctx.clone()),
            pending_thumbs: HashSet::new(),
            textures: HashMap::new(),
            failed_textures: HashSet::new(),
            probing_ids: HashSet::new(),
            system_drives,
            known_folders,
            folders_layer: None,
            layer_pass: None,
            layer_height: None,
            selected_drive_root: None,
            tree_expanded,
            tree_children_cache: HashMap::new(),
            tree_loading: HashSet::new(),
            loader: Loader::new(egui_ctx.clone()),
            last_stats_request: Instant::now(),
            stats_wanted: false,
            index_refresh_wanted: false,
            last_index_refresh: Instant::now(),
            clip_seq: None,
            clip_has_files: false,
            frame_clock: perf::FrameClock::new(),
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
            drag_out_returned: None,
            view_keeper: Default::default(),
            dragging_col: None,
            address_suggestions: Vec::new(),
            address_suggestions_for: String::new(),
            transfer_conflict: None,
            active_transfer: None,
            transfer_cancel: Arc::new(AtomicBool::new(false)),
            confirm_perm_delete: None,
            drive_cmds: Default::default(),
            drive_rename: None,
            ejecting: Vec::new(),
            eject_busy: None,
            ejected: None,
            drives_recheck: None,
            text_preview_cache: None,
            folder_sizes: FolderSizes::default(),
            select_address_once: false,
            dup_exclude_input: String::new(),
            #[cfg(windows)]
            shell_menu: crate::shell_menu::ShellMenu::new(bg_tx.clone(), egui_ctx.clone()),
            open_menu: None,
            last_item_rects: Vec::new(),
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
            show_quick_look: false,
            show_command_palette: false,
            command_palette_query: String::new(),
            command_palette_focus: false,
            command_palette_selected: 0,
        };

        app.saved_tabs_key = (
            app.search_tabs.iter().map(|t| Self::tab_key(&t.location)).collect(),
            app.active_search_tab,
        );
        app.shared_seen = (app.config.ui_font_size, app.config.show_hidden_files, app.config.appearance.clone());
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

    /// Opens a separate Hanap window at the file's folder with the file selected.
    /// Open in new window.
    fn open_folder_in_new_window(&mut self, folder: &str) {
        let started = std::env::current_exe().and_then(|exe| std::process::Command::new(exe).arg(folder).spawn());
        if let Err(e) = started {
            self.status_line = format!("Could not open a new Hanap window: {e}");
        }
    }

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
        // Wait longer here: the result decides the message below.
        self.refresh_active_tab_waiting(Duration::from_secs(3));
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
        let fold_open = self.config.is_section_open("dup_excluded", false);
        let fold = egui::CollapsingHeader::new(title)
            .id_salt("dup_excluded")
            .open(Some(fold_open))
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
        if fold.header_response.clicked() {
            self.config.remember_section("dup_excluded", !fold_open);
            ui.ctx().request_repaint();
        }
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

}

/// Name a file group's open/closed state is saved under (config.section_open).
/// The count is left out so a group stays folded when files come and go.
fn group_fold_key(group_by: GroupBy, name: &str) -> String {
    format!("group:{:?}:{}", group_by, name)
}

impl HanapApp {
    /// One frame of the window (timed by update() below).
    fn update_frame(&mut self, ctx: &Context) {
        self.folders_layer_esc(ctx);
        self.process_bg_events(ctx);
        self.recheck_drives_when_due();
        self.frame_clock.mark("background events");
        self.track_paste_key(ctx);
        self.confirm_text_copy(ctx);
        self.sync_folder_view(ctx);
        self.remember_open_tabs(ctx);
        self.take_settings_from_other_windows(ctx);

        self.frame_clock.mark("tabs and views");
        if self.search_tabs[self.active_search_tab].dirty {
            self.refresh_active_tab();
        }
        self.frame_clock.mark("folder refresh");

        self.last_item_rects = std::mem::take(&mut self.frame_item_rects);
        note_right_press(ctx);
        if self.dragging_paths.is_some() {
            self.drop_target_folder = None;
        }

        let modal_open = self.transfer_conflict.is_some()
            || self.confirm_perm_delete.is_some()
            || self.drive_rename.is_some()
            || self.eject_busy.is_some()
            || self.show_choose_details
            || self.show_command_palette
            || self.show_quick_look;

        // Ctrl+K opens or closes the Command Palette from anywhere.
        if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::K)) {
            if self.show_command_palette {
                self.show_command_palette = false;
            } else {
                self.open_command_palette();
            }
        }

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
                self.request_drives();
                self.tree_children_cache.clear();
                self.folder_sizes.invalidate();
                self.invalidate_covers();
                self.refresh_openers();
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

        // Slim Top Navigation Bar (clean vector mode tabs + Command Palette button)
        egui::TopBottomPanel::top("top_nav")
            .frame(
                egui::Frame::none()
                    .fill(theme::bg_panel())
                    .inner_margin(egui::Margin::symmetric(10.0, 4.0))
                    .stroke(egui::Stroke::new(1.0_f32, theme::border_hairline())),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let small = ui.available_width() < 640.0;
                    if crate::ui_icons::tab_row(
                        ui,
                        crate::ui_icons::Icon::Folder,
                        "Seeker",
                        self.active_tab == ActiveTab::Explorer,
                        small,
                    )
                    .clicked()
                    {
                        self.active_tab = ActiveTab::Explorer;
                    }
                    let dup_label = if self.duplicate_groups.is_empty() {
                        "Duplicates".to_string()
                    } else {
                        format!("Duplicates ({})", self.duplicate_groups.len())
                    };
                    if crate::ui_icons::tab_row(
                        ui,
                        crate::ui_icons::Icon::Duplicates,
                        &dup_label,
                        self.active_tab == ActiveTab::Duplicates,
                        small,
                    )
                    .clicked()
                    {
                        self.active_tab = ActiveTab::Duplicates;
                    }
                    if crate::ui_icons::tab_row(
                        ui,
                        crate::ui_icons::Icon::Sql,
                        "SQL Playground",
                        self.active_tab == ActiveTab::SqlPlayground,
                        small,
                    )
                    .clicked()
                    {
                        self.active_tab = ActiveTab::SqlPlayground;
                    }
                    if crate::ui_icons::tab_row(
                        ui,
                        crate::ui_icons::Icon::Settings,
                        "Drives & Settings",
                        self.active_tab == ActiveTab::DrivesAndSettings,
                        small,
                    )
                    .clicked()
                    {
                        self.active_tab = ActiveTab::DrivesAndSettings;
                    }
                    if crate::ui_icons::tab_row(
                        ui,
                        crate::ui_icons::Icon::Guide,
                        "Guide",
                        self.active_tab == ActiveTab::Guide,
                        small,
                    )
                    .on_hover_text("Guide (F1)")
                    .clicked()
                    {
                        self.active_tab = ActiveTab::Guide;
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if crate::ui_icons::button(
                            ui,
                            crate::ui_icons::Icon::CommandPalette,
                            "Command Palette (Ctrl+K)",
                            true,
                        )
                        .clicked()
                        {
                            self.open_command_palette();
                        }
                    });
                });
            });

        // Bottom Status Bar (Windows Explorer style item + selection summary + quick view toggles)
        egui::TopBottomPanel::bottom("bottom_status")
            .frame(
                egui::Frame::none()
                    .fill(theme::bg_panel())
                    .inner_margin(egui::Margin::symmetric(12.0, 5.0))
                    .stroke(egui::Stroke::new(1.0_f32, theme::border_subtle())),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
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

                        // Last, in the room that is left, so a long message never runs into the buttons.
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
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
                                ui.label(RichText::new(summary).small().color(theme::text_secondary()))
                                    .on_hover_text(format!(
                                        "Indexed total: {} files | {} videos",
                                        self.total_files, self.total_videos
                                    ));
                                ui.separator();
                            }

                            let status_resp = ui.add(
                                egui::Label::new(RichText::new(&self.status_line).small().color(theme::text_secondary()))
                                    .truncate(),
                            );
                            crate::ui_icons::copy_menu(&status_resp, &[("message", &self.status_line)]);
                        });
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
            if !dropped.is_empty() && self.is_own_drag_coming_back(&dropped) {
                // Already reported when the drag ended.
            } else if !dropped.is_empty() {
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
                        painter.rect_filled(rect, 0.0, theme::bg_selected());
                        painter.rect_stroke(
                            rect,
                            0.0,
                            egui::Stroke::new(1.0_f32, theme::accent()),
                        );
                        painter.text(
                            rect.center(),
                            egui::Align2::CENTER_CENTER,
                            text,
                            egui::FontId::proportional(13.0),
                            theme::text_strong(),
                        );
                    }
                }
            }
        }

        // Internal drag-and-drop floating pill & release handling
        if let Some(dragged) = self.dragging_paths.clone() {
            let primary_down = ctx.input(|i| i.pointer.primary_down());
            let ctrl_held = ctx.input(|i| i.modifiers.ctrl);
            let left_window = primary_down
                && ctx
                    .input(|i| i.pointer.latest_pos())
                    .map_or(true, |p| !ctx.screen_rect().contains(p));
            if left_window {
                // Out of Hanap's window: Windows carries the drag on to other programs.
                self.drag_files_out(dragged);
            } else if primary_down {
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
                    painter.rect_filled(rect, 0.0, theme::bg_selected());
                    painter.rect_stroke(
                        rect,
                        0.0,
                        egui::Stroke::new(1.0_f32, theme::border_active()),
                    );
                    painter.text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        label,
                        egui::FontId::proportional(12.5),
                        theme::text_strong(),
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

        // Modals & Overlays
        if self.show_quick_look {
            self.ui_quick_look_overlay(ctx);
        }
        if self.show_command_palette {
            self.ui_command_palette(ctx);
        }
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
        if self.drive_rename.is_some() {
            self.ui_rename_drive_modal(ctx);
        }
        if self.eject_busy.is_some() {
            self.ui_eject_busy_modal(ctx);
        }
        self.run_drive_cmds();

        if let Some(note) = self.folder_sizes.end_frame() {
            self.status_line = note;
        }
    }
}

impl HanapApp {
    fn ui_explorer_tab(&mut self, ctx: &Context) {
        let modal_open = self.transfer_conflict.is_some()
            || self.confirm_perm_delete.is_some()
            || self.drive_rename.is_some()
            || self.eject_busy.is_some()
            || self.show_choose_details
            || self.show_command_palette
            || self.show_quick_look;

        if !modal_open && self.inline_rename.is_none() {
            self.handle_explorer_shortcuts(ctx);
        }

        // As in Windows 10: folders on the left, preview on the right.
        // In a small window the files come first.
        let width = ctx.screen_rect().width();
        if self.config.show_nav_pane && width >= 520.0 {
            egui::SidePanel::left("explorer_folders")
                .resizable(true)
                .default_width(230.0)
                .width_range(140.0..=540.0)
                .show(ctx, |ui| self.ui_nav_pane(ui, false));
        }
        if self.config.show_preview_pane && width >= 800.0 {
            egui::SidePanel::right("explorer_preview")
                .resizable(true)
                .default_width(300.0)
                .width_range(210.0..=640.0)
                .show(ctx, |ui| self.ui_nav_pane(ui, true));
        }

        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(theme::bg_base())
                    .inner_margin(egui::Margin::symmetric(10.0, 6.0)),
            )
            .show(ctx, |ui| {
                self.ui_explorer_top_chrome(ui);

                ui.separator();

            let loading_for: Option<Duration>;
            let (show_this_pc, is_offline, is_live, results_empty, is_all_indexed, is_searching) = {
                let tab = &self.search_tabs[self.active_search_tab];
                loading_for = tab.loading.map(|t| t.elapsed());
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
                        theme::warning(),
                        "📦 Archive drive offline — browsing cached SQLite index",
                    );
                });
                ui.add_space(2.0);
            }

            self.ui_folders_row(ui);

            if is_live {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(
                        RichText::new("Searching folder on disk...")
                            .color(theme::accent_soft()),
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
                if right_clicked(&bg_resp) {
                    self.show_background_menu();
                }

                ui.vertical_centered(|ui| {
                    ui.add_space(50.0);
                    if let Some(waited) = loading_for {
                        // Still being read on the loader thread. Say so only if it takes a while,
                        // so a quick folder does not flash a message.
                        if waited >= Duration::from_millis(250) {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(RichText::new("Loading...").color(theme::text_muted()));
                            });
                        } else {
                            ui.ctx().request_repaint_after(Duration::from_millis(260) - waited);
                        }
                    } else if is_all_indexed && self.total_files == 0 {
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
                        ui.label(RichText::new("This folder is empty.").color(theme::text_muted()));
                    }
                });
                return;
            }

            // Dispatch to all 8 Windows Explorer view modes (each wires its own empty-space context menu)
            self.ui_current_view(ctx, ui);
        });
    }

    /// The file list in the view that is set (the Folders layer uses this too).
    fn ui_current_view(&mut self, ctx: &Context, ui: &mut egui::Ui) {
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
    }
}

impl eframe::App for HanapApp {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        self.frame_clock.begin();
        if self.last_place_check.elapsed() > Duration::from_secs(1) || ctx.input(|i| i.viewport().close_requested()) {
            self.last_place_check = Instant::now();
            if let Some(place) = self.window_place.as_mut() {
                place.save();
            }
        }
        self.update_frame(ctx);
        let (name, path) = self.header_location();
        let place = if path.is_empty() { name } else { path };
        self.frame_clock.end(&self.config.data_dir, &place);
    }
}
