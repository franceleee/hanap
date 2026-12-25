use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::shared_file;

use crate::folder_view::{FolderView, FolderViewException};
use crate::models::{
    default_column_specs, normalize_column_specs, ColumnId, ColumnSpec, DriveConfig, FlourishMode,
    GroupBy, SortOrder, ViewMode,
};

fn default_true() -> bool {
    true
}

fn default_thumb_scale() -> f32 {
    1.0
}

fn default_group_by() -> GroupBy {
    GroupBy::None
}

fn default_pinned_folders() -> Vec<String> {
    Vec::new()
}

fn default_ui_font_size() -> f32 {
    15.0
}

fn default_folders_sort_field() -> ColumnId {
    ColumnId::Name
}

fn default_folders_sort_order() -> SortOrder {
    SortOrder::Asc
}

fn default_sort_field() -> ColumnId {
    ColumnId::Modified
}

fn default_sort_order() -> SortOrder {
    SortOrder::Desc
}

/// The three sections inside the single right-side panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SidebarSection {
    Preview,
    QuickAccess,
    ThisPc,
}

impl SidebarSection {
    pub const ALL: [SidebarSection; 3] = [
        SidebarSection::Preview,
        SidebarSection::QuickAccess,
        SidebarSection::ThisPc,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Preview => "Preview",
            Self::QuickAccess => "Quick Access",
            Self::ThisPc => "This PC",
        }
    }
}

pub fn default_sidebar_order() -> Vec<SidebarSection> {
    SidebarSection::ALL.to_vec()
}

pub fn normalize_sidebar_order(order: &mut Vec<SidebarSection>) {
    let mut clean = Vec::with_capacity(3);
    for &sec in order.iter() {
        if !clean.contains(&sec) {
            clean.push(sec);
        }
    }
    for sec in SidebarSection::ALL {
        if !clean.contains(&sec) {
            clean.push(sec);
        }
    }
    *order = clean;
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    /// Where Hanap stores its SQLite database and thumbnail cache.
    /// Defaults to E:\dev\hanap_data on Windows (never C:\).
    pub data_dir: String,
    /// Optional folder containing ffmpeg.exe and ffprobe.exe.
    /// Leave empty to auto-detect from PATH.
    pub ffmpeg_dir: String,
    /// Configured drives / root folders to index.
    pub drives: Vec<DriveConfig>,
    /// Default view mode in the Search tab.
    pub view_mode: ViewMode,
    /// Show or hide the right-side Preview section (Alt+P).
    #[serde(default = "default_true")]
    pub show_preview_pane: bool,
    /// Show or hide the right-side Navigation sections (Quick Access & This PC).
    #[serde(default = "default_true")]
    pub show_nav_pane: bool,
    /// Display order of the three sections inside the right panel.
    #[serde(default = "default_sidebar_order")]
    pub sidebar_order: Vec<SidebarSection>,
    /// Show hidden and system files while browsing folders.
    #[serde(default)]
    pub show_hidden_files: bool,
    /// Show file name extensions (e.g. .mp4, .txt).
    #[serde(default = "default_true")]
    pub show_file_extensions: bool,
    /// Show Windows-style selection checkboxes on items.
    #[serde(default)]
    pub show_item_checkboxes: bool,
    /// Open files, folders and drives with a single click instead of a double click.
    #[serde(default)]
    pub single_click_open: bool,
    /// Folder memory: reopen the tabs that were open last time when Hanap starts
    /// without a folder to open.
    #[serde(default = "default_true")]
    pub reopen_last_tabs: bool,
    /// [Claude] 1.0.16: folders show a picture from inside them on their front.
    #[serde(default = "default_true")]
    pub show_folder_covers: bool,
    /// Covers picked with "Use as Folder Cover": folder (folder_cover::cover_key) to picture or video.
    #[serde(default)]
    pub folder_cover_choices: BTreeMap<String, String>,
    /// Tabs open when Hanap last closed: a folder path, or "::thispc" / "::all".
    #[serde(default)]
    pub last_tabs: Vec<String>,
    /// Which of last_tabs was in front.
    #[serde(default)]
    pub last_active_tab: usize,
    /// User-pinned Quick Access folders.
    #[serde(default = "default_pinned_folders")]
    pub pinned_folders: Vec<String>,
    /// Thumbnail zoom multiplier (Ctrl + Mouse Wheel or toolbar slider).
    #[serde(default = "default_thumb_scale")]
    pub thumb_scale: f32,
    /// Windows-style Group By mode.
    /// Folders above files whatever Sort by and Group by say.
    #[serde(default)]
    pub folders_on_top: bool,
    /// A folder's subfolders sit behind one Folders row above the files (app/gathered.rs).
    #[serde(default)]
    pub gather_folders: bool,
    /// The sort of the folders behind that row, apart from the files' sort.
    #[serde(default = "default_folders_sort_field")]
    pub folders_sort_field: ColumnId,
    #[serde(default = "default_folders_sort_order")]
    pub folders_sort_order: SortOrder,
    #[serde(default = "default_group_by")]
    pub group_by: GroupBy,
    /// Ordered, toggleable, resizable columns in Details view (Windows Choose Details).
    #[serde(default = "default_column_specs")]
    pub column_specs: Vec<ColumnSpec>,
    /// Sort of the universal folder view. With view_mode, group_by, thumb_scale and
    /// column_specs it makes the view every folder uses (folder_view.rs).
    #[serde(default = "default_sort_field")]
    pub sort_field: ColumnId,
    #[serde(default = "default_sort_order")]
    pub sort_order: SortOrder,
    /// Folders that keep their own view instead of the universal one.
    #[serde(default)]
    pub folder_view_exceptions: Vec<FolderViewException>,
    /// While an exception folder is on screen, the view fields above hold its view and this
    /// holds the universal view, which is what gets saved.
    #[serde(skip)]
    pub universal_view_backup: Option<FolderView>,
    /// [Claude] 1.0.17: the file as this window last read or wrote it (what save() compares
    /// against to find this window's own changes).
    #[serde(skip)]
    pub baseline: Option<Value>,
    /// The file's date and size when last read or written (reload_if_changed).
    #[serde(skip)]
    pub stamp: shared_file::Stamp,
    /// Another config file than the one next to hanap.exe (tests).
    #[serde(skip)]
    pub file_override: Option<PathBuf>,
    /// Set when settings from another window were taken in; the app clears it.
    #[serde(skip)]
    pub changed_elsewhere: bool,
    /// Ambient seasonal flourish effect.
    pub flourish_mode: FlourishMode,
    /// Base UI font size in logical pixels.
    #[serde(default = "default_ui_font_size")]
    pub ui_font_size: f32,
    /// [Claude] 1.0.20: colours, fonts, folder glow and the opens-with badge.
    #[serde(default)]
    pub appearance: crate::theme::Appearance,
    /// Minimum file size in KB for duplicate scanning (default 100 KB).
    pub duplicate_min_kb: u64,
    /// Folders (and everything inside) the duplicate finder leaves alone.
    #[serde(default)]
    pub duplicate_excluded_folders: Vec<String>,
    /// Skip system / noisy folders when scanning.
    pub ignored_folder_names: Vec<String>,
    /// Animation switches (master toggle, speed, each effect).
    #[serde(default)]
    pub anim: crate::anim::AnimSettings,
    /// How hard the background video preview scan works (Gentle by default).
    #[serde(default)]
    pub preview_scan_speed: PreviewScanSpeed,
    /// Open (true) or folded (false) folding sections, by name: right panel sections
    /// ("sidebar:<label>"), This PC groups, file groups ("group:<GroupBy>:<name>") and
    /// Duplicates' excluded folders. A section not listed uses its own default.
    #[serde(default)]
    pub section_open: BTreeMap<String, bool>,
    /// Folders unfolded in the right panel's This PC tree.
    #[serde(default)]
    pub tree_expanded: Vec<String>,
}

/// Background video preview scan speed. Gentle keeps Hanap and the PC responsive while it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum PreviewScanSpeed {
    #[default]
    Gentle,
    Normal,
    Full,
}

impl PreviewScanSpeed {
    pub const ALL: [PreviewScanSpeed; 3] = [Self::Gentle, Self::Normal, Self::Full];

    pub fn label(self) -> &'static str {
        match self {
            Self::Gentle => "Gentle",
            Self::Normal => "Normal",
            Self::Full => "Full speed",
        }
    }

    pub fn tooltip(self) -> &'static str {
        match self {
            Self::Gentle => "Slowest. Lowest priority, one core, short rest after each video. Leave it running while you work.",
            Self::Normal => "Below-normal priority, two cores, brief rest after each video.",
            Self::Full => "As fast as possible. Best when you are away from the PC.",
        }
    }

    pub fn as_u8(self) -> u8 {
        match self {
            Self::Gentle => 0,
            Self::Normal => 1,
            Self::Full => 2,
        }
    }
}

impl Default for AppConfig {
    fn default() -> Self {
        let default_data_dir = default_data_directory();
        let default_drives = default_drive_list();

        Self {
            data_dir: default_data_dir,
            ffmpeg_dir: String::new(),
            drives: default_drives,
            view_mode: ViewMode::Details,
            show_preview_pane: true,
            show_nav_pane: true,
            sidebar_order: default_sidebar_order(),
            show_hidden_files: false,
            show_file_extensions: true,
            show_item_checkboxes: false,
            single_click_open: false,
            reopen_last_tabs: true,
            show_folder_covers: true,
            folder_cover_choices: BTreeMap::new(),
            last_tabs: Vec::new(),
            last_active_tab: 0,
            pinned_folders: Vec::new(),
            thumb_scale: 1.0,
            folders_on_top: false,
            gather_folders: false,
            folders_sort_field: default_folders_sort_field(),
            folders_sort_order: default_folders_sort_order(),
            group_by: GroupBy::None,
            column_specs: default_column_specs(),
            sort_field: default_sort_field(),
            sort_order: default_sort_order(),
            folder_view_exceptions: Vec::new(),
            universal_view_backup: None,
            baseline: None,
            stamp: None,
            file_override: None,
            changed_elsewhere: false,
            flourish_mode: FlourishMode::Auto,
            anim: crate::anim::AnimSettings::default(),
            ui_font_size: default_ui_font_size(),
            appearance: crate::theme::Appearance::default(),
            duplicate_min_kb: 100,
            duplicate_excluded_folders: Vec::new(),
            preview_scan_speed: PreviewScanSpeed::Gentle,
            section_open: BTreeMap::new(),
            tree_expanded: Vec::new(),
            ignored_folder_names: vec![
                "$Recycle.Bin".to_string(),
                "System Volume Information".to_string(),
                "Windows".to_string(),
                "ProgramData".to_string(),
                "node_modules".to_string(),
                ".git".to_string(),
                "target".to_string(),
                "__pycache__".to_string(),
            ],
        }
    }
}

fn default_data_directory() -> String {
    if cfg!(windows) {
        // Keep all caches and database files off C:\ by default.
        if Path::new(r"E:\").exists() {
            r"E:\dev\hanap_data".to_string()
        } else if Path::new(r"A:\").exists() {
            r"A:\dev\hanap_data".to_string()
        } else {
            std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|d| d.join("hanap_data")))
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|| r"E:\dev\hanap_data".to_string())
        }
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join("hanap_data")
            .to_string_lossy()
            .to_string()
    }
}

fn default_drive_list() -> Vec<DriveConfig> {
    if cfg!(windows) {
        let mut drives = Vec::new();
        let presets = [
            (r"A:\", "A: Drive", false, true),
            (r"E:\", "E: Drive", false, true),
            (r"B:\", "B: Archive", true, false),
            (r"C:\", "C: System", false, false),
        ];
        for (root, label, is_archive, watch) in presets {
            if Path::new(root).exists() {
                drives.push(DriveConfig {
                    root_path: root.to_string(),
                    label: label.to_string(),
                    is_archive,
                    watch_enabled: watch,
                });
            }
        }
        if drives.is_empty() {
            drives.push(DriveConfig {
                root_path: r"E:\".to_string(),
                label: "E: Drive".to_string(),
                is_archive: false,
                watch_enabled: true,
            });
        }
        drives
    } else {
        vec![DriveConfig {
            root_path: std::env::current_dir()
                .unwrap_or_else(|_| PathBuf::from("."))
                .to_string_lossy()
                .to_string(),
            label: "Workspace".to_string(),
            is_archive: false,
            watch_enabled: true,
        }]
    }
}

impl AppConfig {
    pub fn config_file_path() -> PathBuf {
        // Store hanap_config.json next to the executable so nothing touches C:\Users\...\AppData.
        if cfg!(windows) {
            if let Ok(exe) = std::env::current_exe() {
                if let Some(dir) = exe.parent() {
                    return dir.join("hanap_config.json");
                }
            }
        }
        PathBuf::from("hanap_config.json")
    }

    /// [Claude] 1.0.17: reads the config shared by every Hanap window. A file that is being
    /// swapped in is read again; one with a bad setting keeps all its other settings; an
    /// unreadable file is copied aside before defaults are used, never silently replaced.
    pub fn load() -> Self {
        Self::load_from(&Self::config_file_path(), false)
    }

    /// `keep_path`: remember `path` as this config's file (tests; the window uses the default).
    pub fn load_from(path: &Path, keep_path: bool) -> Self {
        let mut unreadable = false;
        for attempt in 0..5 {
            match fs::read_to_string(path) {
                Ok(raw) => {
                    if let Some((mut cfg, disk)) = parse_lenient(&raw) {
                        normalize_column_specs(&mut cfg.column_specs);
                        normalize_sidebar_order(&mut cfg.sidebar_order);
                        cfg.baseline = Some(disk);
                        cfg.stamp = shared_file::stamp(path);
                        if keep_path {
                            cfg.file_override = Some(path.to_path_buf());
                        }
                        return cfg;
                    }
                    unreadable = true;
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
                Err(_) => {}
            }
            if attempt < 4 {
                std::thread::sleep(std::time::Duration::from_millis(40));
            }
        }
        if unreadable {
            let mut name = path.file_name().map(|n| n.to_os_string()).unwrap_or_default();
            name.push(".unreadable");
            let _ = fs::copy(path, path.with_file_name(name));
        }
        let mut cfg = Self::default();
        if keep_path {
            cfg.file_override = Some(path.to_path_buf());
        }
        let _ = cfg.save();
        cfg
    }

    fn file_path(&self) -> PathBuf {
        self.file_override.clone().unwrap_or_else(Self::config_file_path)
    }

    /// [Claude] 1.0.17: saves what this window changed since it last read or wrote the file,
    /// merged into what is on disk now, so dozens of windows never undo each other's settings.
    /// Changes other windows made meanwhile are taken into this window too.
    pub fn save(&mut self) -> Result<(), String> {
        let path = self.file_path();
        let mine = self.disk_value()?;
        let _lock = shared_file::FileLock::acquire(&path);
        let disk = fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str::<Value>(raw.trim_start_matches('\u{feff}')).ok())
            .filter(|v| v.is_object());
        let merged = match (disk, &self.baseline) {
            (Some(d), Some(base)) => merge_values(d, base, &mine),
            _ => mine.clone(),
        };
        let text = serde_json::to_string_pretty(&merged).map_err(|e| e.to_string())?;
        shared_file::write_atomic(&path, text.as_bytes())?;
        self.stamp = shared_file::stamp(&path);
        self.baseline = Some(merged.clone());
        if merged != mine {
            self.absorb(&merged);
        }
        Ok(())
    }

    /// [Claude] 1.0.17: takes in settings another window saved. True when something changed
    /// (the app then refreshes what it keeps outside the config, see config_changed_elsewhere).
    pub fn reload_if_changed(&mut self) -> bool {
        let path = self.file_path();
        let now = shared_file::stamp(&path);
        if now.is_none() || now == self.stamp {
            return false;
        }
        self.stamp = now;
        let Some(disk) = fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str::<Value>(raw.trim_start_matches('\u{feff}')).ok())
            .filter(|v| v.is_object())
        else {
            // Being swapped in: try again on the next check.
            self.stamp = None;
            return false;
        };
        if self.baseline.as_ref() == Some(&disk) {
            return false;
        }
        let Ok(mine) = self.disk_value() else {
            return false;
        };
        let merged = match &self.baseline {
            Some(base) => merge_values(disk.clone(), base, &mine),
            None => disk.clone(),
        };
        self.baseline = Some(disk);
        self.absorb(&merged);
        true
    }

    /// Replaces this window's settings with `v`, keeping what only lives in memory. While a
    /// folder with its own view is on screen, its view stays on screen.
    fn absorb(&mut self, v: &Value) {
        let Some((mut fresh, _)) = parse_lenient_value(v.clone()) else {
            return;
        };
        normalize_column_specs(&mut fresh.column_specs);
        normalize_sidebar_order(&mut fresh.sidebar_order);
        if self.universal_view_backup.is_some() {
            let universal = FolderView::universal(&fresh);
            FolderView::live(self, (self.sort_field, self.sort_order)).apply_to(&mut fresh);
            fresh.universal_view_backup = Some(universal);
        }
        fresh.baseline = self.baseline.take();
        fresh.stamp = self.stamp;
        fresh.file_override = self.file_override.take();
        fresh.changed_elsewhere = true;
        *self = fresh;
    }

    /// The config as saved: with the universal view, also while an exception folder is shown.
    fn disk_value(&self) -> Result<Value, String> {
        match &self.universal_view_backup {
            Some(universal) => {
                let mut cfg = self.clone();
                universal.apply_to(&mut cfg);
                serde_json::to_value(&cfg)
            }
            None => serde_json::to_value(self),
        }
        .map_err(|e| e.to_string())
    }

    #[cfg(test)]
    pub fn disk_json(&self) -> Result<String, String> {
        serde_json::to_string_pretty(&self.disk_value()?).map_err(|e| e.to_string())
    }

    /// Whether the folding section `key` is open; `default` until it has been clicked.
    pub fn is_section_open(&self, key: &str, default: bool) -> bool {
        self.section_open.get(key).copied().unwrap_or(default)
    }

    /// Remembers a folding section's state and saves the config.
    pub fn remember_section(&mut self, key: &str, open: bool) {
        self.section_open.insert(key.to_string(), open);
        let _ = self.save();
    }

    pub fn db_path(&self) -> PathBuf {
        PathBuf::from(&self.data_dir).join("hanap.db")
    }

    pub fn thumbs_dir(&self) -> PathBuf {
        PathBuf::from(&self.data_dir).join("thumbs")
    }

    pub fn ensure_data_dirs(&self) -> Result<(), String> {
        fs::create_dir_all(&self.data_dir).map_err(|e| e.to_string())?;
        fs::create_dir_all(self.thumbs_dir()).map_err(|e| e.to_string())?;
        Ok(())
    }
}

/// Reads a config; a setting that does not fit (from another Hanap version, or damaged) falls
/// back to its default instead of losing every other setting.
fn parse_lenient(raw: &str) -> Option<(AppConfig, Value)> {
    let v: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}')).ok()?;
    let disk = v.clone();
    parse_lenient_value(v).map(|(cfg, _)| (cfg, disk))
}

fn parse_lenient_value(v: Value) -> Option<(AppConfig, Value)> {
    if !v.is_object() {
        return None;
    }
    if let Ok(cfg) = serde_json::from_value::<AppConfig>(v.clone()) {
        return Some((cfg, v));
    }
    let mut good = serde_json::to_value(AppConfig::default()).ok()?;
    for (k, val) in v.as_object()? {
        let mut trial = good.clone();
        trial[k.as_str()] = val.clone();
        if serde_json::from_value::<AppConfig>(trial.clone()).is_ok() {
            good = trial;
        }
    }
    let cfg = serde_json::from_value::<AppConfig>(good).ok()?;
    Some((cfg, v))
}

/// [Claude] 1.0.17: `disk` (what is in the file now) plus what this window changed from
/// `base` (what it last read or wrote) to `mine` (what it holds now). Lists and maps are
/// merged entry by entry, so two windows changing different entries both keep theirs.
fn merge_values(mut disk: Value, base: &Value, mine: &Value) -> Value {
    let empty = Map::new();
    let b = base.as_object().unwrap_or(&empty);
    let (Some(d), Some(m)) = (disk.as_object_mut(), mine.as_object()) else {
        return mine.clone();
    };
    for (k, mv) in m {
        let bv = b.get(k);
        if bv == Some(mv) {
            continue;
        }
        match k.as_str() {
            // Each window remembers its own tabs (window_memory.rs); these are no longer written.
            "last_tabs" | "last_active_tab" => {}
            // [Claude] 1.0.20: appearance merged setting by setting, so two windows changing
            // different look settings both keep theirs.
            "section_open" | "folder_cover_choices" | "appearance" => {
                merge_map(d.entry(k.clone()).or_insert_with(|| Value::Object(Map::new())), bv, mv)
            }
            "tree_expanded" | "pinned_folders" | "duplicate_excluded_folders" | "ignored_folder_names" => {
                merge_list(d.entry(k.clone()).or_insert_with(|| Value::Array(Vec::new())), bv, mv)
            }
            "folder_view_exceptions" => {
                merge_keyed(d.entry(k.clone()).or_insert_with(|| Value::Array(Vec::new())), bv, mv)
            }
            _ => {
                d.insert(k.clone(), mv.clone());
            }
        }
    }
    disk
}

fn merge_map(target: &mut Value, base: Option<&Value>, mine: &Value) {
    let (Some(m), Some(t)) = (mine.as_object(), target.as_object_mut()) else {
        *target = mine.clone();
        return;
    };
    let empty = Map::new();
    let b = base.and_then(|v| v.as_object()).unwrap_or(&empty);
    for (k, v) in m {
        if b.get(k) != Some(v) {
            t.insert(k.clone(), v.clone());
        }
    }
    for k in b.keys() {
        if !m.contains_key(k) {
            t.remove(k);
        }
    }
}

fn merge_list(target: &mut Value, base: Option<&Value>, mine: &Value) {
    let (Some(m), Some(t)) = (mine.as_array(), target.as_array_mut()) else {
        *target = mine.clone();
        return;
    };
    let empty = Vec::new();
    let b = base.and_then(|v| v.as_array()).unwrap_or(&empty);
    let added: Vec<&Value> = m.iter().filter(|x| !b.contains(x)).collect();
    let removed: Vec<&Value> = b.iter().filter(|x| !m.contains(x)).collect();
    if added.is_empty() && removed.is_empty() {
        // Only the order changed here (pins moved): this window's order wins.
        *target = mine.clone();
        return;
    }
    t.retain(|x| !removed.contains(&x));
    for a in added {
        if !t.contains(a) {
            t.push(a.clone());
        }
    }
}

/// Lists of folders with settings (folder views): merged per folder.
fn merge_keyed(target: &mut Value, base: Option<&Value>, mine: &Value) {
    fn key(v: &Value) -> String {
        crate::folder_view::folder_key(v.get("path").and_then(|p| p.as_str()).unwrap_or(""))
    }
    let (Some(m), Some(t)) = (mine.as_array(), target.as_array_mut()) else {
        *target = mine.clone();
        return;
    };
    let empty = Vec::new();
    let b = base.and_then(|v| v.as_array()).unwrap_or(&empty);
    for mv in m {
        let k = key(mv);
        if b.iter().any(|bv| key(bv) == k && bv == mv) {
            continue;
        }
        match t.iter_mut().find(|tv| key(tv) == k) {
            Some(tv) => *tv = mv.clone(),
            None => t.push(mv.clone()),
        }
    }
    for bv in b {
        let k = key(bv);
        if !m.iter().any(|mv| key(mv) == k) {
            t.retain(|tv| key(tv) != k);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folded_sections_are_remembered() {
        let mut cfg = AppConfig::default();
        assert!(cfg.is_section_open("sidebar:Preview", true));
        assert!(!cfg.is_section_open("dup_excluded", false));
        cfg.section_open.insert("sidebar:Preview".into(), false);
        cfg.section_open.insert("dup_excluded".into(), true);
        cfg.tree_expanded = vec![r"D:\\Videos".into()];
        let back: AppConfig = serde_json::from_str(&cfg.disk_json().unwrap()).unwrap();
        assert!(!back.is_section_open("sidebar:Preview", true));
        assert!(back.is_section_open("dup_excluded", false));
        assert_eq!(back.tree_expanded, cfg.tree_expanded);
    }

    fn temp_config(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("hanap_cfg_{}_{}", name, std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir.join("hanap_config.json")
    }

    /// [Claude] 1.0.17: several windows saving the one config file never undo each other.
    #[test]
    fn many_windows_keep_each_others_settings() {
        let path = temp_config("windows");
        let mut a = AppConfig::load_from(&path, true);
        let mut b = AppConfig::load_from(&path, true);
        let mut c = AppConfig::load_from(&path, true);

        a.remember_section("sidebar:Preview", false);
        b.tree_expanded.push(r"E:\Photos".into());
        b.save().unwrap();
        assert!(!b.is_section_open("sidebar:Preview", true), "B takes in A's fold while saving");
        c.remember_section("group:Category:Videos", false);
        a.thumb_scale = 1.5;
        a.save().unwrap();
        b.pinned_folders.push(r"E:\Pinned".into());
        b.save().unwrap();
        c.folder_view_exceptions.push(FolderViewException {
            path: r"E:\Own".into(),
            include_subfolders: false,
            view: FolderView::universal(&c),
        });
        c.save().unwrap();
        b.view_mode = ViewMode::LargeIcons;
        b.save().unwrap();

        let fresh = AppConfig::load_from(&path, true);
        assert!(!fresh.is_section_open("sidebar:Preview", true));
        assert!(!fresh.is_section_open("group:Category:Videos", true));
        assert_eq!(fresh.tree_expanded, vec![r"E:\Photos".to_string()]);
        assert_eq!(fresh.thumb_scale, 1.5);
        assert!(fresh.pinned_folders.contains(&r"E:\Pinned".to_string()));
        assert_eq!(fresh.folder_view_exceptions.len(), 1);
        assert_eq!(fresh.view_mode, ViewMode::LargeIcons);

        // A window that saved nothing picks the changes up on its next check.
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert!(a.reload_if_changed());
        assert_eq!(a.view_mode, ViewMode::LargeIcons);
        assert!(a.pinned_folders.contains(&r"E:\Pinned".to_string()));
        assert!(a.changed_elsewhere);

        // Removing works the same way: A unpins, B's other changes stay.
        a.pinned_folders.retain(|p| p != r"E:\Pinned");
        a.save().unwrap();
        b.remember_section("thispc:drives", false);
        let fresh = AppConfig::load_from(&path, true);
        assert!(!fresh.pinned_folders.contains(&r"E:\Pinned".to_string()));
        assert!(!fresh.is_section_open("thispc:drives", true));
        assert_eq!(fresh.folder_view_exceptions.len(), 1);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    /// A folder with its own view stays on screen when another window changes the universal view.
    #[test]
    fn own_view_on_screen_survives_other_windows() {
        let path = temp_config("ownview");
        let mut a = AppConfig::load_from(&path, true);
        let mut b = AppConfig::load_from(&path, true);
        a.universal_view_backup = Some(FolderView::universal(&a));
        a.view_mode = ViewMode::SmallIcons;
        b.thumb_scale = 1.8;
        b.save().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert!(a.reload_if_changed());
        assert_eq!(a.view_mode, ViewMode::SmallIcons, "the folder's own view stays on screen");
        assert_eq!(a.universal_view_backup.as_ref().unwrap().thumb_scale, 1.8);
        a.save().unwrap();
        let fresh = AppConfig::load_from(&path, true);
        assert_eq!(fresh.view_mode, ViewMode::Details, "the own view is not saved as the universal one");
        assert_eq!(fresh.thumb_scale, 1.8);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    /// One bad setting does not cost all the others, and the file is kept aside, not replaced.
    #[test]
    fn a_bad_setting_keeps_the_rest() {
        let path = temp_config("lenient");
        let mut v = serde_json::to_value(AppConfig::default()).unwrap();
        v["view_mode"] = Value::String("NoSuchView".into());
        v["section_open"] = serde_json::json!({"sidebar:Preview": false});
        v["pinned_folders"] = serde_json::json!([r"E:\Keep"]);
        fs::write(&path, serde_json::to_string(&v).unwrap()).unwrap();
        let cfg = AppConfig::load_from(&path, true);
        assert_eq!(cfg.view_mode, ViewMode::Details);
        assert!(!cfg.is_section_open("sidebar:Preview", true));
        assert_eq!(cfg.pinned_folders, vec![r"E:\Keep".to_string()]);

        fs::write(&path, "{ not json").unwrap();
        let cfg = AppConfig::load_from(&path, true);
        assert!(cfg.pinned_folders.is_empty());
        assert_eq!(
            fs::read_to_string(path.with_file_name("hanap_config.json.unreadable")).unwrap(),
            "{ not json"
        );
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }
}
