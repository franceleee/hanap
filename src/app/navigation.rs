//! [Claude] 1.0.7: Tabs, Back / Forward / Up, folder watcher and refreshing the folder view. Moved out of app.rs unchanged.

use super::*;

impl HanapApp {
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

    pub(super) fn refresh_stats(&mut self) {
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

    pub(super) fn mark_all_tabs_dirty(&mut self) {
        for t in &mut self.search_tabs {
            t.dirty = true;
        }
    }

    pub(super) fn refresh_active_tab(&mut self) {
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
}
