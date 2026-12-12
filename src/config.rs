use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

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
    /// Ambient seasonal flourish effect.
    pub flourish_mode: FlourishMode,
    /// Base UI font size in logical pixels.
    #[serde(default = "default_ui_font_size")]
    pub ui_font_size: f32,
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
            group_by: GroupBy::None,
            column_specs: default_column_specs(),
            sort_field: default_sort_field(),
            sort_order: default_sort_order(),
            folder_view_exceptions: Vec::new(),
            universal_view_backup: None,
            flourish_mode: FlourishMode::Auto,
            anim: crate::anim::AnimSettings::default(),
            ui_font_size: default_ui_font_size(),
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

    pub fn load() -> Self {
        let path = Self::config_file_path();
        if let Ok(raw) = fs::read_to_string(&path) {
            if let Ok(mut cfg) = serde_json::from_str::<AppConfig>(&raw) {
                normalize_column_specs(&mut cfg.column_specs);
                normalize_sidebar_order(&mut cfg.sidebar_order);
                return cfg;
            }
        }
        let cfg = Self::default();
        let _ = cfg.save();
        cfg
    }

    /// Writes only the open tabs into the config file, keeping every other setting as it is
    /// on disk, so a second Hanap window does not undo settings changed in the first.
    pub fn save_last_tabs(&mut self, tabs: Vec<String>, active: usize) {
        self.last_tabs = tabs.clone();
        self.last_active_tab = active;
        let path = Self::config_file_path();
        let on_disk = fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str::<AppConfig>(&raw).ok());
        match on_disk {
            Some(mut disk) => {
                disk.last_tabs = tabs;
                disk.last_active_tab = active;
                let _ = disk.save();
            }
            None => {
                let _ = self.save();
            }
        }
    }

    pub fn save(&self) -> Result<(), String> {
        let path = Self::config_file_path();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                let _ = fs::create_dir_all(parent);
            }
        }
        let json = self.disk_json()?;
        fs::write(&path, json).map_err(|e| e.to_string())
    }

    /// The config as saved: with the universal view, also while an exception folder is shown.
    pub fn disk_json(&self) -> Result<String, String> {
        match &self.universal_view_backup {
            Some(universal) => {
                let mut cfg = self.clone();
                universal.apply_to(&mut cfg);
                serde_json::to_string_pretty(&cfg)
            }
            None => serde_json::to_string_pretty(self),
        }
        .map_err(|e| e.to_string())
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
}
