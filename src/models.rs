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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SortField {
    Name,
    Duration,
    Size,
    Modified,
    Resolution,
}

impl SortField {
    pub fn label(&self) -> &'static str {
        match self {
            SortField::Name => "Name",
            SortField::Duration => "Video Length",
            SortField::Size => "File Size",
            SortField::Modified => "Date Modified",
            SortField::Resolution => "Resolution",
        }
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
    ListWithPreview,
    ThumbnailGrid,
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
    pub duration_sec: Option<f64>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub codec: Option<String>,
    pub thumb_path: Option<String>,
    pub probe_status: Option<String>,
}

#[derive(Debug, Clone)]
pub struct SearchQuery {
    pub text: String,
    pub category: FileCategory,
    pub drive_filter: Option<String>,
    pub sort_field: SortField,
    pub sort_order: SortOrder,
    pub limit: usize,
}

impl Default for SearchQuery {
    fn default() -> Self {
        Self {
            text: String::new(),
            category: FileCategory::All,
            drive_filter: None,
            sort_field: SortField::Modified,
            sort_order: SortOrder::Desc,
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
    DuplicateProgress {
        stage: String,
        done: usize,
        total: usize,
    },
    DuplicateFinished {
        groups: Vec<DuplicateGroup>,
    },
    WatcherChanged,
    StatusMessage(String),
}
