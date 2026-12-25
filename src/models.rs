use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FileCategory {
    All,
    Video,
    Image,
    Audio,
    Document,
    Archive,
    Folder,
    Other,
}

impl FileCategory {
    pub fn as_db_str(&self) -> Option<&'static str> {
        match self {
            FileCategory::All => None,
            FileCategory::Video => Some("video"),
            FileCategory::Image => Some("image"),
            FileCategory::Audio => Some("audio"),
            FileCategory::Document => Some("document"),
            FileCategory::Archive => Some("archive"),
            FileCategory::Folder => Some("folder"),
            FileCategory::Other => Some("other"),
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            FileCategory::All => "All",
            FileCategory::Video => "Videos",
            FileCategory::Image => "Images",
            FileCategory::Audio => "Audio",
            FileCategory::Document => "Docs",
            FileCategory::Archive => "Archives",
            FileCategory::Folder => "Folders",
            FileCategory::Other => "Other",
        }
    }

    pub const ALL_FILTERS: [FileCategory; 7] = [
        FileCategory::All,
        FileCategory::Video,
        FileCategory::Image,
        FileCategory::Audio,
        FileCategory::Document,
        FileCategory::Archive,
        FileCategory::Folder,
    ];
}

/// Every available Windows Explorer-style column in Details view (also used for sorting).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ColumnId {
    Name,
    Drive,
    Category,
    Extension,
    Size,
    Duration,
    Resolution,
    FrameWidth,
    FrameHeight,
    Codec,
    Fps,
    Bitrate,
    Modified,
    Created,
    FolderPath,
    FullPath,
}

impl ColumnId {
    pub fn label(&self) -> &'static str {
        match self {
            ColumnId::Name => "Name",
            ColumnId::Drive => "Drive",
            ColumnId::Category => "Type",
            ColumnId::Extension => "Extension",
            ColumnId::Size => "Size",
            ColumnId::Duration => "Length",
            ColumnId::Resolution => "Resolution",
            ColumnId::FrameWidth => "Frame width",
            ColumnId::FrameHeight => "Frame height",
            ColumnId::Codec => "Video codec",
            ColumnId::Fps => "Frame rate",
            ColumnId::Bitrate => "Bitrate",
            ColumnId::Modified => "Date modified",
            ColumnId::Created => "Date created",
            ColumnId::FolderPath => "Folder path",
            ColumnId::FullPath => "Full path",
        }
    }

    pub fn default_width(&self) -> f32 {
        match self {
            ColumnId::Name => 320.0,
            ColumnId::Drive => 58.0,
            ColumnId::Category => 80.0,
            ColumnId::Extension => 72.0,
            ColumnId::Size => 88.0,
            ColumnId::Duration => 86.0,
            ColumnId::Resolution => 100.0,
            ColumnId::FrameWidth => 90.0,
            ColumnId::FrameHeight => 94.0,
            ColumnId::Codec => 85.0,
            ColumnId::Fps => 82.0,
            ColumnId::Bitrate => 95.0,
            ColumnId::Modified => 132.0,
            ColumnId::Created => 132.0,
            ColumnId::FolderPath => 240.0,
            ColumnId::FullPath => 320.0,
        }
    }

    pub fn min_width(&self) -> f32 {
        match self {
            ColumnId::Name => 100.0,
            ColumnId::Drive => 42.0,
            ColumnId::FolderPath | ColumnId::FullPath => 90.0,
            _ => 55.0,
        }
    }

    pub fn max_width(&self) -> f32 {
        match self {
            ColumnId::Name | ColumnId::FolderPath | ColumnId::FullPath => 900.0,
            _ => 300.0,
        }
    }

    pub const ALL: [ColumnId; 16] = [
        ColumnId::Name,
        ColumnId::Drive,
        ColumnId::Duration,
        ColumnId::Resolution,
        ColumnId::Size,
        ColumnId::Modified,
        ColumnId::Category,
        ColumnId::Extension,
        ColumnId::Created,
        ColumnId::FrameWidth,
        ColumnId::FrameHeight,
        ColumnId::Codec,
        ColumnId::Fps,
        ColumnId::Bitrate,
        ColumnId::FolderPath,
        ColumnId::FullPath,
    ];
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColumnSpec {
    pub id: ColumnId,
    pub visible: bool,
    pub width: f32,
}

pub fn default_column_specs() -> Vec<ColumnSpec> {
    ColumnId::ALL
        .iter()
        .map(|&id| {
            let visible = matches!(
                id,
                ColumnId::Name
                    | ColumnId::Drive
                    | ColumnId::Duration
                    | ColumnId::Resolution
                    | ColumnId::Size
                    | ColumnId::Modified
            );
            ColumnSpec {
                id,
                visible,
                width: id.default_width(),
            }
        })
        .collect()
}

/// Ensures any newly added ColumnId variants exist in a loaded config's column list.
pub fn normalize_column_specs(specs: &mut Vec<ColumnSpec>) {
    if specs.is_empty() {
        *specs = default_column_specs();
        return;
    }
    for &id in &ColumnId::ALL {
        if !specs.iter().any(|c| c.id == id) {
            specs.push(ColumnSpec {
                id,
                visible: false,
                width: id.default_width(),
            });
        }
    }
    // Name is always visible (just like Windows Explorer)
    if let Some(name_col) = specs.iter_mut().find(|c| c.id == ColumnId::Name) {
        name_col.visible = true;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SortOrder {
    Asc,
    Desc,
}

impl SortOrder {
    pub fn toggle(&self) -> Self {
        match self {
            SortOrder::Asc => SortOrder::Desc,
            SortOrder::Desc => SortOrder::Asc,
        }
    }

    pub fn arrow(&self) -> &'static str {
        match self {
            SortOrder::Asc => "↑",
            SortOrder::Desc => "↓",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ViewMode {
    ExtraLargeIcons,
    #[serde(alias = "ThumbnailGrid")]
    LargeIcons,
    MediumIcons,
    SmallIcons,
    List,
    #[serde(alias = "ListWithPreview")]
    Details,
    Tiles,
    Content,
}

impl ViewMode {
    pub fn label(&self) -> &'static str {
        match self {
            ViewMode::ExtraLargeIcons => "Extra Large Icons",
            ViewMode::LargeIcons => "Large Icons",
            ViewMode::MediumIcons => "Medium Icons",
            ViewMode::SmallIcons => "Small Icons",
            ViewMode::List => "List",
            ViewMode::Details => "Details",
            ViewMode::Tiles => "Tiles",
            ViewMode::Content => "Content",
        }
    }

    pub fn is_icon_grid(&self) -> bool {
        matches!(
            self,
            ViewMode::ExtraLargeIcons
                | ViewMode::LargeIcons
                | ViewMode::MediumIcons
                | ViewMode::SmallIcons
        )
    }

    pub fn base_card_dims(&self) -> (f32, f32, f32) {
        match self {
            ViewMode::ExtraLargeIcons => (300.0, 245.0, 175.0),
            ViewMode::LargeIcons => (220.0, 195.0, 122.0),
            ViewMode::MediumIcons => (165.0, 155.0, 88.0),
            ViewMode::SmallIcons => (130.0, 118.0, 58.0),
            ViewMode::List | ViewMode::Details | ViewMode::Tiles | ViewMode::Content => {
                (220.0, 195.0, 122.0)
            }
        }
    }

    pub const ALL: [ViewMode; 8] = [
        ViewMode::ExtraLargeIcons,
        ViewMode::LargeIcons,
        ViewMode::MediumIcons,
        ViewMode::SmallIcons,
        ViewMode::List,
        ViewMode::Details,
        ViewMode::Tiles,
        ViewMode::Content,
    ];
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TabLocation {
    ThisPc,
    Folder(String),
    AllIndexed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GroupBy {
    None,
    Drive,
    Category,
    Duration,
    Size,
    Modified,
}

impl GroupBy {
    pub fn label(&self) -> &'static str {
        match self {
            GroupBy::None => "None",
            GroupBy::Drive => "Drive",
            GroupBy::Category => "Category",
            GroupBy::Duration => "Video Length",
            GroupBy::Size => "File Size",
            GroupBy::Modified => "Date Modified",
        }
    }

    pub const ALL: [GroupBy; 6] = [
        GroupBy::None,
        GroupBy::Drive,
        GroupBy::Category,
        GroupBy::Duration,
        GroupBy::Size,
        GroupBy::Modified,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FlourishMode {
    Auto,
    Snow,
    Blossoms,
    Fireflies,
    Leaves,
    Starfield,
    Off,
}

impl FlourishMode {
    pub fn label(&self) -> &'static str {
        match self {
            FlourishMode::Auto => "Auto (Season)",
            FlourishMode::Snow => "Winter Snow",
            FlourishMode::Blossoms => "Spring Blossoms",
            FlourishMode::Fireflies => "Summer Fireflies",
            FlourishMode::Leaves => "Autumn Leaves",
            FlourishMode::Starfield => "Starfield",
            FlourishMode::Off => "Off",
        }
    }

    pub const ALL: [FlourishMode; 7] = [
        FlourishMode::Auto,
        FlourishMode::Snow,
        FlourishMode::Blossoms,
        FlourishMode::Fireflies,
        FlourishMode::Leaves,
        FlourishMode::Starfield,
        FlourishMode::Off,
    ];
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DriveConfig {
    pub root_path: String,
    pub label: String,
    pub is_archive: bool,
    pub watch_enabled: bool,
}

#[derive(Debug, Clone)]
pub struct DriveStats {
    pub root_path: String,
    pub label: String,
    pub is_archive: bool,
    pub watch_enabled: bool,
    pub last_scan_ts: Option<i64>,
    pub file_count: i64,
    pub total_bytes: i64,
}

#[derive(Debug, Clone)]
pub struct FileRecord {
    pub id: i64,
    pub path: String,
    pub name: String,
    pub parent_dir: String,
    pub drive: String,
    pub ext: String,
    pub category: String,
    pub is_dir: bool,
    pub size_bytes: i64,
    pub modified_ts: i64,
    pub created_ts: i64,
    pub duration_sec: Option<f64>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub codec: Option<String>,
    pub fps: Option<f64>,
    pub bitrate_kbps: Option<i64>,
    pub thumb_path: Option<String>,
    pub probe_status: Option<String>,
}

#[derive(Debug, Clone)]
pub struct SearchQuery {
    pub text: String,
    pub category: FileCategory,
    pub drive_filter: Option<String>,
    pub folder_filter: Option<String>,
    pub sort_field: ColumnId,
    pub sort_order: SortOrder,
    /// Folders above files whatever the sort (the Folders on top switch).
    pub folders_first: bool,
    pub limit: usize,
}

impl Default for SearchQuery {
    fn default() -> Self {
        Self {
            text: String::new(),
            category: FileCategory::All,
            drive_filter: None,
            folder_filter: None,
            sort_field: ColumnId::Modified,
            sort_order: SortOrder::Desc,
            folders_first: false,
            limit: 2000,
        }
    }
}

#[derive(Debug, Clone)]
pub struct DuplicateGroup {
    pub hash: String,
    pub size_bytes: i64,
    pub files: Vec<FileRecord>,
}

impl DuplicateGroup {
    pub fn wasted_bytes(&self) -> i64 {
        if self.files.len() <= 1 {
            0
        } else {
            self.size_bytes * (self.files.len() as i64 - 1)
        }
    }
}

#[derive(Debug, Clone)]
pub struct SqlQueryResult {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub elapsed_ms: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictResolution {
    Replace,
    Skip,
    KeepBoth,
}

#[derive(Debug, Clone)]
pub struct FileTransferProgress {
    pub op_label: String,
    pub current_name: String,
    pub items_done: usize,
    pub items_total: usize,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub bytes_per_sec: f64,
}

#[derive(Debug, Clone)]
pub enum BgEvent {
    ScanProgress {
        drive: String,
        scanned: usize,
    },
    ScanFinished {
        drive: String,
        total_indexed: usize,
        removed: usize,
    },
    VideoProbed {
        file_id: i64,
        thumb_path: Option<String>,
    },
    VideoBatchProgress {
        processed: usize,
        remaining: usize,
    },
    /// Sent once when a preview batch worker exits (finished, stopped, or failed).
    VideoBatchEnded {
        run_id: u64,
        processed: usize,
        remaining: usize,
        stopped: bool,
    },
    DuplicateProgress {
        stage: String,
        done: usize,
        total: usize,
    },
    DuplicateFinished {
        groups: Vec<DuplicateGroup>,
        /// true when the user pressed Stop; groups hold the matches confirmed so far.
        stopped: bool,
    },
    /// The scan could not start or run (e.g. database could not open). Existing groups are kept.
    DuplicateFailed(String),
    WatcherChanged,
    StatusMessage(String),
    FileTransferTick(FileTransferProgress),
    FileTransferFinished {
        message: String,
        dest_dir: String,
        moved_pairs: Vec<(String, String)>,
    },
    ActiveDirChanged,
    /// A drive came, went, or got another name, or a personal folder (Downloads...) was moved.
    DrivesChanged,
    /// Hanap's own Eject ended. `in_use`: the drive is still open somewhere, with the programs
    /// Windows named (can be none).
    EjectDone {
        root: String,
        in_use: Option<Vec<String>>,
    },
    /// Hanap's own Eject does not work for this device; let Windows do it.
    EjectWithWindows(String),
    /// Hanap may watch a drive again after an Eject or Format.
    DriveWatchAgain,
    /// Chosen in the right-click menu, for Hanap to carry out (shell_menu.rs).
    MenuPicked {
        id: u64,
        pick: crate::shell_menu::Picked,
    },
    /// A Windows menu item put something new on the clipboard.
    ShellClipboardChanged,
    LiveSearchResults {
        tab_id: usize,
        generation: u64,
        records: Vec<FileRecord>,
    },
}
