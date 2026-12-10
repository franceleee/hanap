//! One view for every folder, with exceptions (Franz, 1.0.9).
//!
//! The universal view (view mode, sort, group, zoom, columns) applies to every folder. A folder
//! on the exceptions list keeps its own view, optionally for its subfolders too. Changing the
//! view in a normal folder changes the universal view; changing it in an exception folder
//! changes only that folder's view.
//!
//! The rest of Hanap reads the view from AppConfig (view_mode, group_by, thumb_scale,
//! column_specs) and the tab's sort. While an exception folder is shown those fields hold its
//! view and the universal one waits in AppConfig::universal_view_backup, which is what gets
//! written to disk.

use serde::{Deserialize, Serialize};

use crate::config::AppConfig;
use crate::models::{normalize_column_specs, ColumnId, ColumnSpec, GroupBy, SortOrder, ViewMode};

pub type Sort = (ColumnId, SortOrder);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FolderView {
    pub view_mode: ViewMode,
    pub group_by: GroupBy,
    pub thumb_scale: f32,
    pub sort_field: ColumnId,
    pub sort_order: SortOrder,
    pub column_specs: Vec<ColumnSpec>,
}

impl FolderView {
    /// The view on screen now, with the given tab sort.
    pub fn live(cfg: &AppConfig, sort: Sort) -> Self {
        Self {
            view_mode: cfg.view_mode,
            group_by: cfg.group_by,
            thumb_scale: cfg.thumb_scale,
            sort_field: sort.0,
            sort_order: sort.1,
            column_specs: cfg.column_specs.clone(),
        }
    }

    /// The universal view, also while an exception folder is shown.
    pub fn universal(cfg: &AppConfig) -> Self {
        cfg.universal_view_backup
            .clone()
            .unwrap_or_else(|| Self::live(cfg, (cfg.sort_field, cfg.sort_order)))
    }

    /// Puts this view on screen (all but the sort, which lives in each tab).
    pub fn apply_to(&self, cfg: &mut AppConfig) {
        cfg.view_mode = self.view_mode;
        cfg.group_by = self.group_by;
        cfg.thumb_scale = self.thumb_scale;
        cfg.column_specs = self.column_specs.clone();
    }

    pub fn sort(&self) -> Sort {
        (self.sort_field, self.sort_order)
    }

    /// Short description for Settings, e.g. "Details, Name ↑, no groups".
    pub fn summary(&self) -> String {
        let group = if self.group_by == GroupBy::None {
            "no groups".to_string()
        } else {
            format!("grouped by {}", self.group_by.label())
        };
        format!(
            "{}, sorted by {} {}, {}",
            self.view_mode.label(),
            self.sort_field.label(),
            self.sort_order.arrow(),
            group
        )
    }
}

/// A folder that keeps its own view.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FolderViewException {
    pub path: String,
    /// Its subfolders use the same view (unless they have their own).
    #[serde(default)]
    pub include_subfolders: bool,
    pub view: FolderView,
}

/// Comparison key for a folder path: backslashes, no trailing backslash, lower case.
pub fn folder_key(path: &str) -> String {
    path.trim()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

/// The exception that decides this folder's view: the folder's own entry, or else the
/// nearest parent that includes its subfolders.
pub fn exception_for(folder: &str, list: &[FolderViewException]) -> Option<usize> {
    let key = folder_key(folder);
    if key.is_empty() {
        return None;
    }
    if let Some(i) = list.iter().position(|e| folder_key(&e.path) == key) {
        return Some(i);
    }
    list.iter()
        .enumerate()
        .filter(|(_, e)| e.include_subfolders)
        .filter_map(|(i, e)| {
            let k = folder_key(&e.path);
            (!k.is_empty() && key.starts_with(&format!("{}\\", k))).then_some((i, k.len()))
        })
        .max_by_key(|(_, len)| *len)
        .map(|(i, _)| i)
}

/// What the keeper needs the app to do after a sync.
#[derive(Debug, Default, PartialEq)]
pub struct SyncResult {
    /// A view changed and the config should be saved.
    pub save: bool,
    /// The active tab must switch to this sort (and refresh).
    pub sort: Option<Sort>,
}

struct Shown {
    tab_id: usize,
    /// folder_key of the exception in charge, None for the universal view.
    owner: Option<String>,
    view: FolderView,
}

/// Remembers which view is on screen, saves the user's changes to it, and swaps views when
/// the folder or tab changes. Call sync once per frame.
#[derive(Default)]
pub struct ViewKeeper {
    shown: Option<Shown>,
}

impl ViewKeeper {
    /// The tab whose sort is part of the view on screen.
    pub fn shown_tab(&self) -> Option<usize> {
        self.shown.as_ref().map(|s| s.tab_id)
    }

    /// folder_key of the exception whose view is on screen.
    pub fn owner(&self) -> Option<&str> {
        self.shown.as_ref().and_then(|s| s.owner.as_deref())
    }

    /// `shown_tab_sort`: the current sort of the tab named by shown_tab (None if it closed).
    /// `tab_id`, `folder`, `tab_sort`: the active tab now.
    pub fn sync(
        &mut self,
        cfg: &mut AppConfig,
        shown_tab_sort: Option<Sort>,
        tab_id: usize,
        folder: Option<&str>,
        tab_sort: Sort,
    ) -> SyncResult {
        let mut res = SyncResult::default();

        // 1. Keep what the user changed since the last frame.
        if let Some(shown) = &mut self.shown {
            let sort = shown_tab_sort.unwrap_or(shown.view.sort());
            let live = FolderView::live(cfg, sort);
            if live != shown.view {
                res.save = store(cfg, shown.owner.as_deref(), &live);
                shown.view = live;
            }
        }

        // 2. Another folder or tab: put its view on screen.
        let owner = folder
            .and_then(|f| exception_for(f, &cfg.folder_view_exceptions))
            .map(|i| folder_key(&cfg.folder_view_exceptions[i].path));
        if self
            .shown
            .as_ref()
            .is_some_and(|s| s.tab_id == tab_id && s.owner == owner)
        {
            return res;
        }
        let view = load(cfg, owner.as_deref());
        if view.sort() != tab_sort {
            res.sort = Some(view.sort());
        }
        self.shown = Some(Shown { tab_id, owner, view });
        res
    }

    /// The view a folder shows (live if it is the one on screen).
    pub fn view_for(&self, cfg: &AppConfig, folder: &str, live_sort: Sort) -> FolderView {
        match exception_for(folder, &cfg.folder_view_exceptions) {
            Some(i) => {
                let e = &cfg.folder_view_exceptions[i];
                if self.owner() == Some(folder_key(&e.path).as_str()) {
                    FolderView::live(cfg, live_sort)
                } else {
                    e.view.clone()
                }
            }
            None if self.owner().is_none() => FolderView::live(cfg, live_sort),
            None => FolderView::universal(cfg),
        }
    }
}

fn store(cfg: &mut AppConfig, owner: Option<&str>, live: &FolderView) -> bool {
    match owner {
        Some(key) => match cfg
            .folder_view_exceptions
            .iter_mut()
            .find(|e| folder_key(&e.path) == key)
        {
            Some(e) => {
                e.view = live.clone();
                true
            }
            // Removed from the list meanwhile: nothing to keep.
            None => false,
        },
        None => {
            // The rest of the universal view already sits in the config fields.
            cfg.sort_field = live.sort_field;
            cfg.sort_order = live.sort_order;
            true
        }
    }
}

fn load(cfg: &mut AppConfig, owner: Option<&str>) -> FolderView {
    let own = owner.and_then(|key| {
        cfg.folder_view_exceptions
            .iter()
            .find(|e| folder_key(&e.path) == key)
            .map(|e| e.view.clone())
    });
    let mut view = match own {
        Some(v) => {
            if cfg.universal_view_backup.is_none() {
                cfg.universal_view_backup = Some(FolderView::universal(cfg));
            }
            v
        }
        None => cfg
            .universal_view_backup
            .take()
            .unwrap_or_else(|| FolderView::universal(cfg)),
    };
    normalize_column_specs(&mut view.column_specs);
    view.apply_to(cfg);
    view
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAME_UP: Sort = (ColumnId::Name, SortOrder::Asc);
    const DEFAULT_SORT: Sort = (ColumnId::Modified, SortOrder::Desc);

    fn exception(cfg: &AppConfig, path: &str, subfolders: bool) -> FolderViewException {
        FolderViewException {
            path: path.to_string(),
            include_subfolders: subfolders,
            view: FolderView::universal(cfg),
        }
    }

    #[test]
    fn matching_folders() {
        let cfg = AppConfig::default();
        let list = vec![
            exception(&cfg, r"E:\Videos", true),
            exception(&cfg, r"E:\Videos\Clips", false),
            exception(&cfg, r"E:\Docs\", false),
        ];
        assert_eq!(exception_for(r"e:\videos", &list), Some(0));
        assert_eq!(exception_for(r"E:\Videos\2024\May", &list), Some(0));
        assert_eq!(exception_for(r"E:\Videos\Clips", &list), Some(1));
        // Clips has no subfolder rule, so its subfolders follow Videos.
        assert_eq!(exception_for(r"E:\Videos\Clips\Old", &list), Some(0));
        assert_eq!(exception_for(r"E:\VideosOld", &list), None);
        assert_eq!(exception_for("E:/Docs", &list), Some(2));
        assert_eq!(exception_for(r"E:\Docs\Sub", &list), None);
        assert_eq!(exception_for(r"C:\", &list), None);
    }

    /// Steps through folders like the app does each frame.
    struct Sim {
        cfg: AppConfig,
        keeper: ViewKeeper,
        sorts: Vec<Sort>, // per tab id
    }

    impl Sim {
        fn new() -> Self {
            Self { cfg: AppConfig::default(), keeper: ViewKeeper::default(), sorts: vec![DEFAULT_SORT; 4] }
        }
        fn show(&mut self, tab: usize, folder: &str) -> SyncResult {
            let shown_sort = self.keeper.shown_tab().map(|t| self.sorts[t]);
            let r = self.keeper.sync(&mut self.cfg, shown_sort, tab, Some(folder), self.sorts[tab]);
            if let Some(s) = r.sort {
                self.sorts[tab] = s;
            }
            r
        }
    }

    #[test]
    fn one_view_everywhere() {
        let mut s = Sim::new();
        s.show(0, r"E:\A");
        s.cfg.view_mode = ViewMode::LargeIcons;
        s.sorts[0] = NAME_UP;
        assert!(s.show(0, r"E:\A").save);
        assert_eq!(s.cfg.sort_field, ColumnId::Name);
        s.show(0, r"E:\B");
        assert_eq!(s.cfg.view_mode, ViewMode::LargeIcons);
        // A new tab takes the universal sort instead of its own default.
        let r = s.show(1, r"E:\C");
        assert_eq!(r.sort, Some(NAME_UP));
        // A tab in the background with an old sort: switching to it takes the universal sort
        // and does not count its old sort as a change.
        s.sorts[0] = DEFAULT_SORT;
        let r = s.show(0, r"E:\B");
        assert!(!r.save);
        assert_eq!(r.sort, Some(NAME_UP));
        assert_eq!(s.cfg.sort_field, ColumnId::Name);
    }

    #[test]
    fn exception_keeps_its_own_view() {
        let mut s = Sim::new();
        s.cfg.view_mode = ViewMode::Details;
        let ex = exception(&s.cfg, r"E:\Videos", true);
        s.cfg.folder_view_exceptions.push(ex);

        s.show(0, r"E:\Videos\2024");
        s.cfg.view_mode = ViewMode::ExtraLargeIcons;
        s.cfg.thumb_scale = 1.6;
        s.sorts[0] = NAME_UP;
        assert!(s.show(0, r"E:\Videos\2024").save);

        // Saved to disk: the universal view, not the one on screen.
        let disk: AppConfig = serde_json::from_str(&s.cfg.disk_json().unwrap()).unwrap();
        assert_eq!(disk.view_mode, ViewMode::Details);
        assert_eq!(disk.sort_field, ColumnId::Modified);
        assert_eq!(disk.folder_view_exceptions[0].view.view_mode, ViewMode::ExtraLargeIcons);

        // A normal folder gets the universal view back.
        let r = s.show(0, r"E:\Music");
        assert_eq!(s.cfg.view_mode, ViewMode::Details);
        assert_eq!(s.cfg.thumb_scale, 1.0);
        assert_eq!(r.sort, Some(DEFAULT_SORT));
        assert!(s.cfg.universal_view_backup.is_none());

        // And the exception comes back as it was left.
        let r = s.show(0, r"E:\Videos");
        assert_eq!(s.cfg.view_mode, ViewMode::ExtraLargeIcons);
        assert_eq!(r.sort, Some(NAME_UP));
    }

    #[test]
    fn removing_an_exception_while_inside_it() {
        let mut s = Sim::new();
        let ex = exception(&s.cfg, r"E:\Photos", false);
        s.cfg.folder_view_exceptions.push(ex);
        s.show(0, r"E:\Photos");
        s.cfg.view_mode = ViewMode::Tiles;
        s.show(0, r"E:\Photos");
        s.cfg.folder_view_exceptions.clear();
        s.cfg.view_mode = ViewMode::List; // changed after removal: thrown away
        let r = s.show(0, r"E:\Photos");
        assert!(!r.save);
        assert_eq!(s.cfg.view_mode, ViewMode::Details);
        assert!(s.cfg.universal_view_backup.is_none());
    }

    #[test]
    fn old_config_files_still_load() {
        let old = r#"{"data_dir":"X:\\d","ffmpeg_dir":"","drives":[],"view_mode":"Tiles","flourish_mode":"Off","duplicate_min_kb":100,"ignored_folder_names":[]}"#;
        let cfg: AppConfig = serde_json::from_str(old).unwrap();
        assert_eq!(cfg.view_mode, ViewMode::Tiles);
        assert_eq!((cfg.sort_field, cfg.sort_order), DEFAULT_SORT);
        assert!(cfg.folder_view_exceptions.is_empty());
    }
}
