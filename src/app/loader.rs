//! [Claude] 1.0.14: Folder listings, searches, index totals, the drive list and tree subfolders
//! are read on worker threads, so the window keeps drawing while the disk or CPU is busy.
//! Explorer works the same way. The UI sends a job and applies the answer when it arrives
//! (navigation.rs waits a few milliseconds first, so a quick folder still shows at once).

use super::*;

use std::path::PathBuf;

/// What a tab needs read, with everything copied out of the tab at the moment of asking.
pub(super) struct TabJob {
    pub tab_id: usize,
    pub gen: u64,
    pub location: TabLocation,
    pub query: SearchQuery,
    pub searching: bool,
    pub search_all: bool,
    pub show_hidden: bool,
    pub db_path: PathBuf,
}

pub(super) enum TabOutcome {
    /// New items for the tab.
    Records {
        records: Vec<FileRecord>,
        offline_archive: bool,
    },
    /// Reading failed: show the message; `clear` empties the list (a folder that could not be read).
    Failed { message: String, clear: bool },
    /// The folder is not indexed: the UI starts a live disk search for it.
    NeedsLiveSearch { dir: String },
    /// Nothing to change (no database).
    Unchanged,
}

pub(super) enum LoadResult {
    Tab {
        tab_id: usize,
        gen: u64,
        outcome: TabOutcome,
    },
    Stats {
        counts: (i64, i64, i64),
        drive_stats: Option<Vec<DriveStats>>,
    },
    /// The drives, and where Desktop, Downloads and so on are now.
    Drives(Vec<DriveInfo>, Vec<KnownFolder>),
    TreeChildren {
        path: String,
        children: Vec<(String, String)>,
    },
}

enum FastJob {
    Tab(TabJob),
    Tree { path: String, show_hidden: bool },
}

enum SlowJob {
    Stats { db_path: PathBuf },
    Drives,
}

/// Two workers: one for what the user is looking at (folders, searches, tree), one for totals
/// and the drive list (a sleeping drive can take seconds to answer and must not hold up a folder).
pub(super) struct Loader {
    fast_tx: Sender<FastJob>,
    slow_tx: Sender<SlowJob>,
    res_rx: Receiver<LoadResult>,
}

impl Loader {
    pub fn new(ctx: Context) -> Self {
        let (fast_tx, fast_rx) = crossbeam_channel::unbounded::<FastJob>();
        let (slow_tx, slow_rx) = crossbeam_channel::unbounded::<SlowJob>();
        let (res_tx, res_rx) = crossbeam_channel::unbounded::<LoadResult>();
        {
            let tx = res_tx.clone();
            let ctx = ctx.clone();
            std::thread::spawn(move || run_fast(fast_rx, tx, ctx));
        }
        std::thread::spawn(move || run_slow(slow_rx, res_tx, ctx));
        Self {
            fast_tx,
            slow_tx,
            res_rx,
        }
    }

    pub fn load_tab(&self, job: TabJob) {
        let _ = self.fast_tx.send(FastJob::Tab(job));
    }

    pub fn load_tree(&self, path: String, show_hidden: bool) {
        let _ = self.fast_tx.send(FastJob::Tree { path, show_hidden });
    }

    pub fn load_stats(&self, db_path: PathBuf) {
        let _ = self.slow_tx.send(SlowJob::Stats { db_path });
    }

    pub fn load_drives(&self) {
        let _ = self.slow_tx.send(SlowJob::Drives);
    }

    pub fn try_recv(&self) -> Option<LoadResult> {
        self.res_rx.try_recv().ok()
    }

    pub fn recv_timeout(&self, wait: Duration) -> Option<LoadResult> {
        self.res_rx.recv_timeout(wait).ok()
    }
}

/// Keeps one database connection per worker, reopened if the data folder changes.
fn db_for<'a>(slot: &'a mut Option<(PathBuf, Database)>, path: &Path) -> Option<&'a Database> {
    let stale = match slot {
        Some((p, _)) => p != path,
        None => true,
    };
    if stale {
        *slot = Database::open(path).ok().map(|d| (path.to_path_buf(), d));
    }
    slot.as_ref().map(|(_, d)| d)
}

fn run_fast(rx: Receiver<FastJob>, tx: Sender<LoadResult>, ctx: Context) {
    let mut db: Option<(PathBuf, Database)> = None;
    while let Ok(first) = rx.recv() {
        // Only the newest request per tab matters; the same folder is listed once.
        let mut tabs: Vec<TabJob> = Vec::new();
        let mut trees: Vec<(String, bool)> = Vec::new();
        let mut take = |job: FastJob| match job {
            FastJob::Tab(t) => {
                tabs.retain(|o| o.tab_id != t.tab_id);
                tabs.push(t);
            }
            FastJob::Tree { path, show_hidden } => {
                if !trees.iter().any(|(p, _)| p == &path) {
                    trees.push((path, show_hidden));
                }
            }
        };
        take(first);
        while let Ok(more) = rx.try_recv() {
            take(more);
        }
        for job in tabs {
            let outcome = load_tab(&job, &mut db);
            if tx
                .send(LoadResult::Tab {
                    tab_id: job.tab_id,
                    gen: job.gen,
                    outcome,
                })
                .is_err()
            {
                return;
            }
            ctx.request_repaint();
        }
        for (path, show_hidden) in trees {
            let children = list_subdirectories(Path::new(&path), show_hidden);
            if tx.send(LoadResult::TreeChildren { path, children }).is_err() {
                return;
            }
            ctx.request_repaint();
        }
    }
}

fn run_slow(rx: Receiver<SlowJob>, tx: Sender<LoadResult>, ctx: Context) {
    crate::util::lower_this_thread(crate::util::WorkPriority::Low);
    let mut db: Option<(PathBuf, Database)> = None;
    while let Ok(first) = rx.recv() {
        let mut stats: Option<PathBuf> = None;
        let mut drives = false;
        let mut take = |job: SlowJob| match job {
            SlowJob::Stats { db_path } => stats = Some(db_path),
            SlowJob::Drives => drives = true,
        };
        take(first);
        while let Ok(more) = rx.try_recv() {
            take(more);
        }
        if let Some(path) = stats {
            if let Some(d) = db_for(&mut db, &path) {
                let counts = d.total_counts();
                let drive_stats = d.get_drive_stats().ok();
                if tx.send(LoadResult::Stats { counts, drive_stats }).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
        }
        if drives {
            if tx.send(LoadResult::Drives(list_system_drives(), get_known_folders())).is_err() {
                return;
            }
            ctx.request_repaint();
        }
    }
}

/// The reading half of what refresh_active_tab used to do on the UI thread (unchanged rules).
fn load_tab(job: &TabJob, slot: &mut Option<(PathBuf, Database)>) -> TabOutcome {
    let query = &job.query;
    if job.searching {
        if let TabLocation::Folder(ref dir) = job.location {
            if !job.search_all {
                let dir_exists = Path::new(dir).exists();
                let has_indexed = db_for(slot, &job.db_path)
                    .map(|d| d.has_indexed_files_in_folder(dir))
                    .unwrap_or(false);
                if dir_exists && !has_indexed {
                    // Folder is not indexed in SQLite: the UI runs the WalkDir search.
                    return TabOutcome::NeedsLiveSearch { dir: dir.clone() };
                }
                let mut scoped = query.clone();
                scoped.folder_filter = Some(dir.clone());
                scoped.drive_filter = None;
                return match db_for(slot, &job.db_path) {
                    Some(d) => match d.search(&scoped) {
                        Ok(records) => TabOutcome::Records {
                            records,
                            offline_archive: false,
                        },
                        Err(e) => TabOutcome::Failed {
                            message: format!("Search error: {}", e),
                            clear: false,
                        },
                    },
                    None => TabOutcome::Unchanged,
                };
            }
        }
        // Global search across all indexed drives
        let mut global_q = query.clone();
        global_q.folder_filter = None;
        return match db_for(slot, &job.db_path) {
            Some(d) => match d.search(&global_q) {
                Ok(records) => TabOutcome::Records {
                    records,
                    offline_archive: false,
                },
                Err(e) => TabOutcome::Failed {
                    message: format!("Search error: {}", e),
                    clear: false,
                },
            },
            None => TabOutcome::Unchanged,
        };
    }

    match &job.location {
        TabLocation::ThisPc => TabOutcome::Records {
            records: Vec::new(),
            offline_archive: false,
        },
        TabLocation::AllIndexed => match db_for(slot, &job.db_path) {
            Some(d) => match d.search(query) {
                Ok(records) => TabOutcome::Records {
                    records,
                    offline_archive: false,
                },
                Err(_) => TabOutcome::Unchanged,
            },
            None => TabOutcome::Unchanged,
        },
        TabLocation::Folder(dir) => {
            let dir_path = Path::new(dir);
            if dir_path.exists() {
                match read_directory_entries(dir_path, job.show_hidden) {
                    Ok(mut entries) => {
                        if let Some(d) = db_for(slot, &job.db_path) {
                            if let Ok(meta_map) = d.get_metadata_for_dir(dir) {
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
                        sort_records(&mut entries, query);
                        TabOutcome::Records {
                            records: entries,
                            offline_archive: false,
                        }
                    }
                    Err(e) => TabOutcome::Failed {
                        message: e,
                        clear: true,
                    },
                }
            } else {
                // Offline archive drive fallback from SQLite
                match db_for(slot, &job.db_path) {
                    Some(d) => match d.list_children_from_index(dir) {
                        Ok(mut entries) => {
                            sort_records(&mut entries, query);
                            TabOutcome::Records {
                                records: entries,
                                offline_archive: true,
                            }
                        }
                        Err(e) => TabOutcome::Failed {
                            message: e,
                            clear: true,
                        },
                    },
                    None => TabOutcome::Records {
                        records: Vec::new(),
                        offline_archive: true,
                    },
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("hanap_loader_{}_{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn wait_for(loader: &Loader) -> LoadResult {
        loader
            .recv_timeout(Duration::from_secs(10))
            .expect("the loader answered")
    }

    #[test]
    fn folder_is_listed_on_the_worker() {
        let dir = temp_dir("folder");
        std::fs::write(dir.join("b.txt"), "x").unwrap();
        std::fs::write(dir.join("a.txt"), "x").unwrap();
        std::fs::create_dir(dir.join("sub")).unwrap();
        let loader = Loader::new(Context::default());
        let folder = normalize_windows_path(&dir.to_string_lossy());
        loader.load_tab(TabJob {
            tab_id: 7,
            gen: 3,
            location: TabLocation::Folder(folder),
            query: SearchQuery::default(),
            searching: false,
            search_all: false,
            show_hidden: false,
            db_path: dir.join("test.db"),
        });
        match wait_for(&loader) {
            LoadResult::Tab {
                tab_id,
                gen,
                outcome: TabOutcome::Records {
                    records,
                    offline_archive,
                },
            } => {
                assert_eq!((tab_id, gen), (7, 3));
                assert!(!offline_archive);
                let mut names: Vec<String> = records.iter().map(|r| r.name.clone()).collect();
                names.sort();
                assert_eq!(names, vec!["a.txt", "b.txt", "sub"]);
            }
            _ => panic!("expected the folder's items"),
        }
        drop(loader);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Franz: the order follows the sort only, unless Folders on top is on. Then folders come first,
    /// also as a group of their own when the list is grouped.
    #[test]
    fn folders_mix_with_files_unless_kept_on_top() {
        let dir = temp_dir("mixed");
        let data = temp_dir("mixed_data");
        std::fs::write(dir.join("a.txt"), "x").unwrap();
        std::fs::create_dir(dir.join("m")).unwrap();
        std::fs::write(dir.join("z.txt"), "x").unwrap();
        let loader = Loader::new(Context::default());
        for (order, folders_first, expected) in [
            (SortOrder::Asc, false, ["a.txt", "m", "z.txt"]),
            (SortOrder::Desc, false, ["z.txt", "m", "a.txt"]),
            (SortOrder::Asc, true, ["m", "a.txt", "z.txt"]),
        ] {
            loader.load_tab(TabJob {
                tab_id: 1,
                gen: 1,
                location: TabLocation::Folder(normalize_windows_path(&dir.to_string_lossy())),
                query: SearchQuery {
                    sort_field: ColumnId::Name,
                    sort_order: order,
                    folders_first,
                    ..Default::default()
                },
                searching: false,
                search_all: false,
                show_hidden: false,
                db_path: data.join("test.db"),
            });
            match wait_for(&loader) {
                LoadResult::Tab { outcome: TabOutcome::Records { records, .. }, .. } => {
                    let names: Vec<&str> = records.iter().map(|r| r.name.as_str()).collect();
                    assert_eq!(names, expected);
                    // All were made today: one group, or Folders above it.
                    let groups: Vec<String> = group_results(&records, GroupBy::Modified, folders_first)
                        .into_iter()
                        .map(|(name, _)| name)
                        .collect();
                    let on_top: &[&str] = if folders_first { &["Folders", "Today"] } else { &["Today"] };
                    assert_eq!(groups, on_top);
                }
                _ => panic!("expected the folder's items"),
            }
        }
        drop(loader);
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn missing_folder_falls_back_to_the_index() {
        let dir = temp_dir("offline");
        let loader = Loader::new(Context::default());
        loader.load_tab(TabJob {
            tab_id: 1,
            gen: 1,
            location: TabLocation::Folder("Q:\\hanap_no_such_folder".to_string()),
            query: SearchQuery::default(),
            searching: false,
            search_all: false,
            show_hidden: false,
            db_path: dir.join("test.db"),
        });
        match wait_for(&loader) {
            LoadResult::Tab {
                outcome: TabOutcome::Records { offline_archive, .. },
                ..
            } => assert!(offline_archive),
            _ => panic!("expected an offline (index) listing"),
        }
        drop(loader);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tree_children_and_totals_arrive() {
        let dir = temp_dir("tree");
        std::fs::create_dir(dir.join("one")).unwrap();
        std::fs::create_dir(dir.join("two")).unwrap();
        let loader = Loader::new(Context::default());
        let folder = normalize_windows_path(&dir.to_string_lossy());
        loader.load_tree(folder.clone(), false);
        loader.load_stats(dir.join("test.db"));
        let mut got_tree = false;
        let mut got_stats = false;
        while !(got_tree && got_stats) {
            match wait_for(&loader) {
                LoadResult::TreeChildren { path, children } => {
                    assert_eq!(path, folder);
                    let names: Vec<&str> = children.iter().map(|(n, _)| n.as_str()).collect();
                    assert_eq!(names.len(), 2, "{names:?}");
                    got_tree = true;
                }
                LoadResult::Stats { counts, .. } => {
                    assert_eq!(counts.0, 0);
                    got_stats = true;
                }
                _ => {}
            }
        }
        drop(loader);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
