//! [Claude] 1.0.7: Tabs, Back / Forward / Up, folder watcher and refreshing the folder view. Moved out of app.rs unchanged.

use super::*;

impl HanapApp {
    /// How a tab is written into config.last_tabs.
    pub(super) fn tab_key(loc: &TabLocation) -> String {
        match loc {
            TabLocation::ThisPc => "::thispc".to_string(),
            TabLocation::AllIndexed => "::all".to_string(),
            TabLocation::Folder(p) => p.clone(),
        }
    }

    /// Folder memory: the tabs saved last time and which one was in front. Folders that are
    /// gone (deleted, or on a drive that is not plugged in) are skipped; None when none are left.
    #[cfg(test)]
    pub(super) fn saved_tabs(config: &AppConfig) -> Option<(Vec<TabLocation>, usize)> {
        Self::tabs_from_keys(&config.last_tabs, config.last_active_tab)
    }

    /// Tabs from saved keys (window_memory.rs or the old config.last_tabs).
    pub(super) fn tabs_from_keys(keys: &[String], front: usize) -> Option<(Vec<TabLocation>, usize)> {
        let mut locs = Vec::new();
        let mut active = 0;
        for (i, key) in keys.iter().enumerate() {
            let loc = match key.as_str() {
                "::thispc" => TabLocation::ThisPc,
                "::all" => TabLocation::AllIndexed,
                p if !p.is_empty() && Path::new(p).is_dir() => TabLocation::Folder(p.to_string()),
                _ => continue,
            };
            if i <= front {
                active = locs.len();
            }
            locs.push(loc);
        }
        if locs.is_empty() {
            None
        } else {
            Some((locs, active))
        }
    }

    /// Folder memory: saves the open tabs whenever they change, and once more when the
    /// window closes, so the last Hanap window closed decides what reopens next time.
    pub(super) fn remember_open_tabs(&mut self, ctx: &Context) {
        let closing = ctx.input(|i| i.viewport().close_requested());
        let same = self.saved_tabs_key.1 == self.active_search_tab
            && self.saved_tabs_key.0.len() == self.search_tabs.len()
            && self
                .search_tabs
                .iter()
                .zip(&self.saved_tabs_key.0)
                .all(|(t, k)| Self::tab_key(&t.location) == *k);
        if same && !closing {
            return;
        }
        let keys: Vec<String> = self.search_tabs.iter().map(|t| Self::tab_key(&t.location)).collect();
        self.saved_tabs_key = (keys.clone(), self.active_search_tab);
        // [Claude] 1.0.17: each window keeps its own file (window_memory.rs), so windows no
        // longer overwrite each other's tabs, and a closed window is told apart from an ended one.
        let active = self.active_search_tab;
        if let Some(m) = self.window_memory.as_mut() {
            if closing {
                m.closing(keys, active);
            } else {
                m.save(keys, active);
            }
        }
    }

    pub(super) fn open_new_explorer_tab(&mut self, location: TabLocation) {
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

    pub(super) fn close_explorer_tab(&mut self, idx: usize) {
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

    pub(super) fn navigate_active_tab(&mut self, loc: TabLocation, push_history: bool) {
        self.selected_drive_root = None;
        self.inline_rename = None;
        self.search_tabs[self.active_search_tab].navigate_to(loc, push_history);
        self.refresh_active_tab();
        self.sync_active_folder_watcher();
    }

    pub(super) fn go_back(&mut self) {
        let tab = &mut self.search_tabs[self.active_search_tab];
        if let Some(prev) = tab.back_stack.pop() {
            tab.forward_stack.push(HistoryEntry {
                location: tab.location.clone(),
                scroll_y: tab.scroll_y,
                primary_selected: tab.primary_selected.clone(),
            });
            tab.navigate_to(prev.location, false);
            tab.restore_scroll_y = Some(prev.scroll_y);
            self.flourish.turn_sky(crate::flourish::SkyTurn::Back);
            tab.pending_restore_selection = prev.primary_selected;
            self.selected_drive_root = None;
            self.inline_rename = None;
            self.refresh_active_tab();
            self.sync_active_folder_watcher();
        }
    }

    pub(super) fn go_forward(&mut self) {
        let tab = &mut self.search_tabs[self.active_search_tab];
        if let Some(next) = tab.forward_stack.pop() {
            tab.back_stack.push(HistoryEntry {
                location: tab.location.clone(),
                scroll_y: tab.scroll_y,
                primary_selected: tab.primary_selected.clone(),
            });
            tab.navigate_to(next.location, false);
            tab.restore_scroll_y = Some(next.scroll_y);
            self.flourish.turn_sky(crate::flourish::SkyTurn::Forward);
            tab.pending_restore_selection = next.primary_selected;
            self.selected_drive_root = None;
            self.inline_rename = None;
            self.refresh_active_tab();
            self.sync_active_folder_watcher();
        }
    }

    pub(super) fn sync_active_folder_watcher(&mut self) {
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

    pub(super) fn go_up(&mut self) {
        let loc = self.search_tabs[self.active_search_tab].location.clone();
        match loc {
            TabLocation::Folder(path) => {
                self.flourish.turn_sky(crate::flourish::SkyTurn::Up);
                if let Some(parent) = parent_of_path(&path) {
                    self.navigate_active_tab(TabLocation::Folder(parent), true);
                } else {
                    self.navigate_active_tab(TabLocation::ThisPc, true);
                }
            }
            TabLocation::AllIndexed => {
                self.flourish.turn_sky(crate::flourish::SkyTurn::Up);
                self.navigate_active_tab(TabLocation::ThisPc, true);
            }
            TabLocation::ThisPc => {}
        }
    }

    /// Asks the worker for the index totals (Drives & Settings, status bar); applied when they arrive.
    pub(super) fn refresh_stats(&mut self) {
        self.last_stats_request = Instant::now();
        self.stats_wanted = false;
        self.loader.load_stats(self.config.db_path());
    }

    /// Asks the worker to list the drives again (a sleeping drive can take seconds to answer).
    pub(super) fn request_drives(&mut self) {
        self.loader.load_drives();
    }

    pub(super) fn mark_all_tabs_dirty(&mut self) {
        for t in &mut self.search_tabs {
            t.dirty = true;
        }
    }

    /// [Claude] 1.0.14: the folder or search is read on a worker thread (loader.rs). This waits a
    /// moment so a quick folder still appears at once; a slow one shows "Loading" instead of
    /// freezing the window. (Measured under full load, bench.rs: a 1,500-file folder took about
    /// 100 ms, so a longer wait only held up the window.)
    pub(super) fn refresh_active_tab(&mut self) {
        self.refresh_active_tab_waiting(Duration::from_millis(20));
    }

    /// Like refresh_active_tab, waiting up to `wait` for the answer (zero: do not wait).
    pub(super) fn refresh_active_tab_waiting(&mut self, wait: Duration) {
        let idx = self.active_search_tab.min(self.search_tabs.len() - 1);
        let db_path = self.config.db_path();
        let show_hidden = self.config.show_hidden_files;
        let tab = &mut self.search_tabs[idx];
        tab.gather_folders = self.config.gather_folders;
        let searching = tab.is_searching();
        tab.dirty = false;

        if !searching && tab.location == TabLocation::ThisPc {
            tab.search_generation += 1;
            tab.results.clear();
            tab.folders.clear();
            tab.is_offline_archive = false;
            tab.is_live_searching = false;
            tab.loading = None;
            tab.loaded_location = Some(TabLocation::ThisPc);
            return;
        }

        // A different place: drop the old items at once so nothing acts on them by mistake.
        if tab.loaded_location.as_ref() != Some(&tab.location) {
            tab.results.clear();
            tab.folders.clear();
            tab.loaded_location = None;
        }
        tab.search_generation += 1;
        let gen = tab.search_generation;
        let tab_id = tab.id;
        if tab.loading.is_none() {
            tab.loading = Some(Instant::now());
        }
        self.loader.load_tab(TabJob {
            tab_id,
            gen,
            location: tab.location.clone(),
            query: tab.query.clone(),
            searching,
            search_all: tab.search_all_drives,
            show_hidden,
            db_path,
        });

        let deadline = Instant::now() + wait;
        loop {
            let pending = self
                .search_tabs
                .iter()
                .any(|t| t.id == tab_id && t.search_generation == gen && t.loading.is_some());
            if !pending {
                break;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            match self.loader.recv_timeout(left) {
                Some(res) => self.apply_load_result(res),
                None => break,
            }
        }
    }

    /// Takes in everything the loader workers have finished.
    pub(super) fn drain_loader(&mut self) {
        while let Some(res) = self.loader.try_recv() {
            self.apply_load_result(res);
        }
    }

    pub(super) fn apply_load_result(&mut self, res: LoadResult) {
        match res {
            LoadResult::Stats {
                counts,
                drive_stats,
            } => {
                let (f, v, p) = counts;
                self.total_files = f;
                self.total_videos = v;
                self.pending_videos = p;
                if let Some(stats) = drive_stats {
                    self.drive_stats = stats;
                }
            }
            LoadResult::Drives(drives, folders) => {
                self.known_folders = folders;
                self.apply_drives(drives);
            }
            LoadResult::TreeChildren { path, children } => {
                self.tree_loading.remove(&path);
                self.tree_children_cache.insert(path, children);
            }
            LoadResult::Tab {
                tab_id,
                gen,
                outcome,
            } => {
                let show_hidden = self.config.show_hidden_files;
                let ignored = self.config.ignored_folder_names.clone();
                let bg_tx = self.bg_tx.clone();
                let Some(tab) = self.search_tabs.iter_mut().find(|t| t.id == tab_id) else {
                    return;
                };
                if tab.search_generation != gen {
                    return; // an older answer: a newer request is on its way
                }
                tab.loading = None;
                match outcome {
                    TabOutcome::Records {
                        records,
                        offline_archive,
                    } => {
                        tab.results = tab.gather(records);
                        tab.is_offline_archive = offline_archive;
                        tab.is_live_searching = false;
                        tab.loaded_location = Some(tab.location.clone());
                    }
                    TabOutcome::Failed { message, clear } => {
                        if clear {
                            tab.results.clear();
                            tab.folders.clear();
                        }
                        tab.is_live_searching = false;
                        tab.loaded_location = Some(tab.location.clone());
                        self.status_line = message;
                    }
                    TabOutcome::NeedsLiveSearch { dir } => {
                        tab.is_offline_archive = false;
                        tab.is_live_searching = true;
                        tab.folders.clear();
                        tab.loaded_location = Some(tab.location.clone());
                        launch_live_disk_search(
                            tab_id,
                            gen,
                            dir,
                            tab.query.clone(),
                            show_hidden,
                            ignored,
                            bg_tx,
                        );
                        return;
                    }
                    TabOutcome::Unchanged => {}
                }

                if let Some(sel_path) = tab.pending_restore_selection.take() {
                    if let Some(pos) = tab
                        .results
                        .iter()
                        .position(|r| r.path.eq_ignore_ascii_case(&sel_path))
                    {
                        let real_path = tab.results[pos].path.clone();
                        tab.selected_paths.clear();
                        tab.selected_paths.insert(real_path.clone());
                        tab.primary_selected = Some(real_path);
                        tab.selection_anchor = Some(pos);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_memory_skips_missing_folders() {
        let dir = std::env::temp_dir().join("hanap_folder_memory_test");
        let _ = std::fs::create_dir_all(&dir);
        let here = dir.to_string_lossy().to_string();
        let gone = dir.join("not_here").to_string_lossy().to_string();
        let mut cfg = AppConfig::default();

        // The front tab was a folder that is gone: the tab before it comes to the front.
        cfg.last_tabs = vec!["::thispc".into(), here.clone(), gone.clone(), "::all".into()];
        cfg.last_active_tab = 2;
        let (locs, active) = HanapApp::saved_tabs(&cfg).unwrap();
        assert_eq!(
            locs,
            vec![TabLocation::ThisPc, TabLocation::Folder(here.clone()), TabLocation::AllIndexed]
        );
        assert_eq!(active, 1);

        // Keys round-trip.
        for loc in &locs {
            cfg.last_tabs = vec![HanapApp::tab_key(loc)];
            cfg.last_active_tab = 0;
            assert_eq!(HanapApp::saved_tabs(&cfg).unwrap().0, vec![loc.clone()]);
        }

        // Nothing left: start the normal way.
        cfg.last_tabs = vec![gone];
        assert!(HanapApp::saved_tabs(&cfg).is_none());
        cfg.last_tabs.clear();
        assert!(HanapApp::saved_tabs(&cfg).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
